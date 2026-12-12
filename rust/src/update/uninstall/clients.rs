//! Read-only uninstall planning. Never run a discovered client or write a profile.
use crate::{
    client_management,
    update::{
        client_profiles::{self, Status},
        install::Settings,
        instructions::{guarded, read},
        manifests::{FileIdentity, Result},
        ownership, storage,
    },
};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    env, fs,
    ops::Range,
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
};

pub(super) struct Binding {
    pub name: String,
    pub path: PathBuf,
    pub before: FileIdentity,
    pub after: Vec<u8>,
}

#[derive(Default)]
pub(super) struct Clients {
    pub paths: std::collections::BTreeMap<String, (PathBuf, PathBuf)>,
    pub bindings: Vec<Binding>,
    pub skills: Vec<PathBuf>,
    pub preserved: Vec<PathBuf>,
    pub preserved_clients: Vec<String>,
}

const INVALID: &str = "The client configuration is ambiguous or invalid. Preserve it and review the profile before removal.";
const OTHER_PROFILE: &str = "A different client profile was recorded. Review the original profile before removing this connection.";

pub(super) fn inspect(root: &Path, settings: &Settings) -> Result<Clients> {
    let home = PathBuf::from(env::var_os("HOME").ok_or("HOME is missing")?);
    let codex = env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".codex"));
    inspect_with(root, settings, &home, &codex)
}

// A missing profile is allowed. A broken link, permission error or unreadable
// profile is not proof that its binding disappeared.
fn exists(path: &Path) -> Result<bool> {
    if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
        return Err("Invalid client profile path.".into());
    }
    for parent in path.ancestors() {
        match fs::symlink_metadata(parent) {
            Ok(_) => {
                guarded(parent)?;
                return Ok(parent == path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err("Could not inspect the client profile.".into()),
        }
    }
    Err("Client profile parent missing.".into())
}

pub(super) fn inspect_with(
    root: &Path,
    settings: &Settings,
    home: &Path,
    codex_home: &Path,
) -> Result<Clients> {
    let configs = [codex_home.join("config.toml"), home.join(".claude.json")];
    let skills = [
        codex_home.join("skills/inkscape-mcp"),
        home.join(".claude/skills/inkscape-mcp"),
    ];
    if home.to_str().is_none()
        || codex_home.to_str().is_none()
        || skills[0] == skills[1]
        || configs
            .iter()
            .chain(&skills)
            .any(|p| p.starts_with(root) || root.starts_with(p))
    {
        return Err(OTHER_PROFILE.into());
    }
    // A name in clients.json does not identify a HOME or CODEX_HOME. Treat
    // saved destinations only as a veto, never as authority to open those paths.
    let recorded = root.join("backups/legacy-configuration/clients.json");
    if exists(&recorded)? {
        let names: Vec<String> =
            serde_json::from_slice(&read(&recorded, 8192)?).map_err(|_| INVALID)?;
        if names
            .iter()
            .any(|n| !matches!(n.as_str(), "codex" | "claude"))
            || names.iter().collect::<BTreeSet<_>>().len() != names.len()
        {
            return Err(INVALID.into());
        }
    }
    let durable = client_profiles::recorded(root)?;
    if durable
        .iter()
        .any(|(path, status)| *status == Status::Registered && !configs.contains(path))
    {
        return Err(OTHER_PROFILE.into());
    }
    // Saving a new registration without changing the selected pair leaves the
    // last rollback plan alone. Its profile may appear only in the preparation.
    for record in ["installation-last.json", "installation-prepared.json"] {
        let path = root.join(record);
        if !exists(&path)? {
            continue;
        }
        let plan: Value = storage::json(&path).map_err(|_| OTHER_PROFILE)?;
        let destinations = plan["changes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|change| change["destination"].as_str());
        let observations = plan["observations"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(key, _)| key.as_str());
        for path in destinations.chain(observations).map(Path::new) {
            if durable.get(path) == Some(&Status::Disconnected) {
                continue;
            }
            if configs
                .iter()
                .any(|p| p.file_name() == path.file_name() && path != p)
            {
                return Err(OTHER_PROFILE.into());
            }
        }
    }
    let mut clients = Clients::default();
    // A previously disconnected profile can still have a saved skill.
    // Never open it from a different profile, even when it was managed.
    for skill in settings.skills.iter().filter(|p| !skills.contains(p)) {
        if !durable.iter().any(|(path, status)| {
            *status == Status::Disconnected
                && path.parent().is_some_and(|dir| {
                    let relative = if path.ends_with(".claude.json") {
                        ".claude/skills/inkscape-mcp"
                    } else {
                        "skills/inkscape-mcp"
                    };
                    dir.join(relative) == *skill
                })
        }) {
            return Err(OTHER_PROFILE.into());
        }
        clients.preserved.push(skill.clone());
    }
    for ((name, path), skill) in ["codex", "claude"].into_iter().zip(configs).zip(skills) {
        clients
            .paths
            .insert(name.into(), (path.clone(), skill.clone()));
        let mut foreign = false;
        if exists(&path)? {
            let meta = fs::symlink_metadata(&path).map_err(|_| INVALID)?;
            if !meta.is_file() || meta.nlink() != 1 {
                return Err(INVALID.into());
            }
            let bytes = read(&path, super::CLIENT_LIMIT).map_err(|_| INVALID)?;
            let text = std::str::from_utf8(&bytes).map_err(|_| INVALID)?;
            check_other_servers(root, name, text)?;
            if let Some(entry) =
                client_management::installation_entry(name, text).map_err(|_| INVALID)?
            {
                let command = entry["command"].as_str().map(Path::new);
                if command.is_some_and(|p| uses_installation(root, p)) {
                    if ownership::assess(root, Some(&entry), &skill).status != "selected" {
                        return Err("A custom client command uses this installation. Review it before removing the connection.".into());
                    }
                    clients.bindings.push(Binding {
                        name: name.into(),
                        path,
                        before: FileIdentity::of(&bytes),
                        after: disconnect(name, text)?,
                    });
                } else {
                    foreign = true;
                    clients.preserved_clients.push(name.into());
                }
            }
        }
        match fs::symlink_metadata(&skill) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Ok(meta)
                if !foreign
                    && meta.is_dir()
                    && settings.skills.contains(&skill)
                    && pristine_skill(root, &skill).unwrap_or(false) =>
            {
                clients.skills.push(skill)
            }
            _ => clients.preserved.push(skill),
        }
    }
    Ok(clients)
}

// Resolving an alias can veto removal, but never grants permission to edit
// the entry. Ownership still requires the exact recorded command.
fn uses_installation(root: &Path, command: &Path) -> bool {
    command.starts_with(root)
        || command.is_absolute() && command.canonicalize().is_ok_and(|p| p.starts_with(root))
}

// A second registration under another name is user-managed. Do not remove
// that entry or move the executable it still uses.
fn check_other_servers(root: &Path, name: &str, text: &str) -> Result<()> {
    if text.is_empty() {
        return Ok(());
    }
    let (key, profile): (_, Value) = match name {
        "codex" => (
            "mcp_servers",
            serde_json::to_value(toml::from_str::<toml::Value>(text).map_err(|_| INVALID)?)
                .map_err(|_| INVALID)?,
        ),
        "claude" => (
            "mcpServers",
            serde_json::from_str(text).map_err(|_| INVALID)?,
        ),
        _ => return Err(INVALID.into()),
    };
    if profile[key].as_object().is_some_and(|entries| {
        entries.iter().any(|(key, server)| {
            key != "inkscape"
                && server["command"]
                    .as_str()
                    .is_some_and(|p| uses_installation(root, Path::new(p)))
        })
    }) {
        return Err(
            "Another client registration uses this installation. Review it before removal.".into(),
        );
    }
    Ok(())
}

// Inventory alone omits empty directories. Require the exact managed layout,
// including the upstream copies, so user additions always stay in the profile.
pub(super) fn pristine_skill(root: &Path, skill: &Path) -> Result<bool> {
    for (directory, expected) in [
        (
            "",
            &[
                ".inkscape-mcp-owner",
                ".inkscape-mcp-upstream",
                "SKILL.md",
                "agents",
            ][..],
        ),
        ("agents", &["openai.yaml"]),
        (".inkscape-mcp-upstream", &["SKILL.md", "agents"]),
        (".inkscape-mcp-upstream/agents", &["openai.yaml"]),
    ] {
        let dir = skill.join(directory);
        guarded(&dir)?;
        let mut found = 0;
        for child in fs::read_dir(dir).map_err(|e| e.to_string())? {
            let child = child.map_err(|e| e.to_string())?;
            if !expected.iter().any(|name| child.file_name() == *name) {
                return Ok(false);
            }
            let meta = fs::symlink_metadata(child.path()).map_err(|e| e.to_string())?;
            if !meta.is_dir() && (!meta.is_file() || meta.nlink() != 1) {
                return Ok(false);
            }
            found += 1;
        }
        if found != expected.len() {
            return Ok(false);
        }
    }
    let owner = read(&skill.join(".inkscape-mcp-owner"), 8192)?;
    if owner.strip_suffix(b"\n").unwrap_or(&owner) != root.as_os_str().as_encoded_bytes() {
        return Ok(false);
    }
    for file in ["SKILL.md", "agents/openai.yaml"] {
        if read(&skill.join(file), 256 * 1024)?
            != read(&skill.join(".inkscape-mcp-upstream").join(file), 256 * 1024)?
        {
            return Ok(false);
        }
    }
    Ok(ownership::known_skill(root, skill))
}

// Never restore arbitrary archived configuration. Its only difference from
// the published bytes must be the exact binding owned by this installation.
pub(super) fn detached_identity(
    root: &Path,
    name: &str,
    skill: &Path,
    original: &[u8],
) -> Result<FileIdentity> {
    let text = std::str::from_utf8(original).map_err(|_| INVALID)?;
    let entry = client_management::installation_entry(name, text).map_err(|_| INVALID)?;
    if ownership::assess(root, entry.as_ref(), skill).status != "selected" {
        return Err(INVALID.into());
    }
    Ok(FileIdentity::of(&disconnect(name, text)?))
}

fn disconnect(name: &str, text: &str) -> Result<Vec<u8>> {
    let after = match name {
        "codex" => {
            let mut document = text
                .parse::<toml_edit::DocumentMut>()
                .map_err(|_| INVALID)?;
            document
                .get_mut("mcp_servers")
                .and_then(toml_edit::Item::as_table_like_mut)
                .and_then(|servers| servers.remove("inkscape"))
                .ok_or(INVALID)?;
            document.to_string()
        }
        "claude" => {
            // Keep every unrelated byte, including unknown settings, number
            // spellings and escaped strings. Serde locates the value boundaries.
            let (servers, _) = member(text, "mcpServers")?;
            let (entry, removed) = member(&text[servers.clone()], "inkscape")?;
            member(&text[servers.clone()][entry], "command")?;
            let mut updated = text.to_owned();
            updated.replace_range(
                servers.start + removed.start..servers.start + removed.end,
                "",
            );
            updated
        }
        _ => return Err(INVALID.into()),
    };
    if client_management::installation_entry(name, &after)
        .map_err(|_| INVALID)?
        .is_some()
    {
        return Err(INVALID.into());
    }
    Ok(after.into_bytes())
}

// The full document has already parsed. Reject ambiguous duplicate keys along
// the selected path. Return the value and the member including one separator.
fn member(object: &str, wanted: &str) -> Result<(Range<usize>, Range<usize>)> {
    let offset = |rest: &str| object.len() - rest.len();
    let mut rest = object.trim_start().strip_prefix('{').ok_or(INVALID)?;
    let mut previous_comma = None;
    let mut found = None;
    let mut seen = BTreeSet::new();
    loop {
        rest = rest.trim_start();
        let start = offset(rest);
        let mut keys = serde_json::Deserializer::from_str(rest).into_iter::<String>();
        let key = keys.next().ok_or(INVALID)?.map_err(|_| INVALID)?;
        rest = rest[keys.byte_offset()..]
            .trim_start()
            .strip_prefix(':')
            .ok_or(INVALID)?
            .trim_start();
        let value = offset(rest);
        let mut values =
            serde_json::Deserializer::from_str(rest).into_iter::<serde::de::IgnoredAny>();
        values.next().ok_or(INVALID)?.map_err(|_| INVALID)?;
        rest = &rest[values.byte_offset()..];
        let end = offset(rest);
        rest = rest.trim_start();
        let comma = rest.starts_with(',');
        if key == wanted {
            let removal = if comma {
                start..offset(rest) + 1
            } else {
                previous_comma.unwrap_or(start)..end
            };
            found = Some((value..end, removal));
        }
        if !seen.insert(key) {
            return Err(INVALID.into());
        }
        if !comma {
            return found.ok_or_else(|| INVALID.into());
        }
        previous_comma = Some(offset(rest));
        rest = &rest[1..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::{
        instructions,
        storage::{inventory, mkdir, write, write_json},
    };
    use serde_json::json;
    use std::os::unix::fs::symlink;

    struct Fixture {
        _temp: tempfile::TempDir,
        root: PathBuf,
        home: PathBuf,
        codex: PathBuf,
        settings: Settings,
    }

    impl Fixture {
        fn new() -> Self {
            let temp = tempfile::tempdir().unwrap();
            let home = temp.path().canonicalize().unwrap();
            let root = home.join("MCP installation");
            let codex = home.join("custom codex");
            mkdir(&root.join("backups/legacy-configuration")).unwrap();
            mkdir(&codex).unwrap();
            let settings = Settings {
                format: 1,
                legacy_skill_owner: home.join("legacy"),
                environment: Default::default(),
                skills: Vec::new(),
            };
            Self {
                _temp: temp,
                root,
                home,
                codex,
                settings,
            }
        }
        fn inspect(&self) -> Result<Clients> {
            inspect_with(&self.root, &self.settings, &self.home, &self.codex)
        }
        fn launcher(&self) -> PathBuf {
            self.root.join("bin/inkscape-mcp-launcher")
        }
        fn add_skill(&mut self) -> PathBuf {
            let skill = self.codex.join("skills/inkscape-mcp");
            let files = instructions::default_files();
            for dir in [skill.clone(), skill.join(".inkscape-mcp-upstream")] {
                mkdir(&dir.join("agents")).unwrap();
                for file in ["SKILL.md", "agents/openai.yaml"] {
                    write(
                        &dir.join(file),
                        &files[&format!("skills/inkscape-mcp/{file}")],
                    )
                    .unwrap();
                }
            }
            write(
                &skill.join(".inkscape-mcp-owner"),
                self.root.as_os_str().as_encoded_bytes(),
            )
            .unwrap();
            self.settings.skills.push(skill.clone());
            skill
        }
    }

    #[test]
    fn both_clients_are_planned_without_execution_or_writes_and_other_settings_survive() {
        let f = Fixture::new();
        let codex = f.codex.join("config.toml");
        let claude = f.home.join(".claude.json");
        let original = "# my settings\nmodel = 'example'\n[mcp_servers.other]\n# unrelated server\ncustom = 42\n";
        let text =
            client_management::installation_registration("codex", original, &f.launcher()).unwrap();
        write(&codex, text.as_bytes()).unwrap();
        let saved = r#"{"other":{"color":"blue"},"mcpServers":{"extra":{"timeout":1e+02},"third":{"data":["},", "a"]}}}"#;
        let entry = json!({"command":f.launcher(),"type":"stdio","args":[],"timeout":42,"env":{"SOME_VAR":"private"}});
        let text = saved.replace("\"third\"", &format!("\"inkscape\":{entry},\"third\""));
        write(&claude, text.as_bytes()).unwrap();
        let before = inventory(&f.home, 65536).unwrap();
        let plan = f.inspect().unwrap();
        assert_eq!(before, inventory(&f.home, 65536).unwrap());
        assert_eq!(plan.bindings.len(), 2);
        for binding in plan.bindings {
            assert_eq!(
                binding.before,
                FileIdentity::of(&fs::read(&binding.path).unwrap())
            );
            if binding.name == "codex" {
                assert_eq!(binding.path, codex);
                assert_eq!(binding.after, original.as_bytes());
            } else {
                assert_eq!(binding.path, claude);
                assert_eq!(binding.after, saved.as_bytes());
            }
        }
    }

    #[test]
    fn claude_single_first_last_and_escaped_keys_survive_precise_removal() {
        for entries in [
            r#""inkscape":{"command":"test"}"#,
            r#""inkscape":{"command":"test"} , "other":true"#,
            r#""other":true , "\u0069nkscape":{"command":"test"}"#,
        ] {
            let text = format!(r#"{{"mcpServers":{{{entries}}}}}"#);
            let result: Value =
                serde_json::from_slice(&disconnect("claude", &text).unwrap()).unwrap();
            assert_eq!(result["mcpServers"].get("inkscape"), None);
            if entries.contains("other") {
                assert_eq!(result["mcpServers"]["other"], true);
            }
        }
        for ambiguous in [
            r#"{"mcpServers":{"inkscape":{"command":"a","command":"b"}}}"#,
            r#"{"mcpServers":{"inkscape":{},"inkscape":{"command":"a"}}}"#,
            r#"{"mcpServers":{},"mcpServers":{"inkscape":{"command":"a"}}}"#,
        ] {
            assert!(disconnect("claude", ambiguous).is_err());
        }
    }

    #[test]
    fn foreign_registration_protects_the_skill_and_a_custom_command_blocks_removal() {
        let mut f = Fixture::new();
        let skill = f.add_skill();
        let config = f.codex.join("config.toml");
        write(
            &config,
            b"[mcp_servers.inkscape]\ncommand = '/other/launcher'\n",
        )
        .unwrap();
        let plan = f.inspect().unwrap();
        assert_eq!(plan.preserved_clients, ["codex"]);
        assert_eq!(plan.preserved, [skill]);
        assert!(plan.bindings.is_empty() && plan.skills.is_empty());
        for extra in [
            "args=['--custom']",
            "url='https://example.invalid'",
            "type='http'",
        ] {
            let text = format!(
                "[mcp_servers.inkscape]\ncommand='{}'\n{extra}\n",
                f.launcher().display()
            );
            write(&config, text.as_bytes()).unwrap();
            assert!(f.inspect().is_err());
        }
    }

    #[test]
    fn another_registration_using_the_same_launcher_is_not_orphaned() {
        let f = Fixture::new();
        for (config, text) in [
            (
                f.codex.join("config.toml"),
                format!(
                    "[mcp_servers.other]\ncommand = '{}'\n",
                    f.launcher().display()
                ),
            ),
            (
                f.home.join(".claude.json"),
                json!({"mcpServers":{"other":{"command":f.launcher()}}}).to_string(),
            ),
        ] {
            write(&config, text.as_bytes()).unwrap();
            assert!(f.inspect().is_err());
            assert_eq!(fs::read(&config).unwrap(), text.as_bytes());
            fs::remove_file(config).unwrap();
        }
    }

    #[test]
    fn aliases_to_the_same_launcher_veto_removal_without_authorizing_an_edit() {
        let f = Fixture::new();
        mkdir(&f.root.join("bin")).unwrap();
        write(&f.launcher(), b"fixture").unwrap();
        let alias = f.home.join("alias");
        symlink(f.launcher(), &alias).unwrap();
        let config = f.home.join(".claude.json");
        for command in [
            alias,
            f.codex
                .join("../MCP installation/bin/inkscape-mcp-launcher"),
        ] {
            for key in ["inkscape", "another"] {
                let text = json!({"mcpServers":{(key):{"command":command}}}).to_string();
                write(&config, text.as_bytes()).unwrap();
                assert!(f.inspect().is_err());
                assert_eq!(fs::read(&config).unwrap(), text.as_bytes());
            }
        }
    }

    #[test]
    fn only_unchanged_owned_recognized_skills_can_move() {
        for scenario in [
            "clean",
            "owner",
            "edited",
            "untracked",
            "custom baseline",
            "extra",
            "empty directory",
            "linked",
        ] {
            let mut f = Fixture::new();
            let skill = f.add_skill();
            match scenario {
                "clean" => {}
                "owner" => write(&skill.join(".inkscape-mcp-owner"), b"/other").unwrap(),
                "edited" => write(&skill.join("agents/openai.yaml"), b"user override").unwrap(),
                "untracked" => f.settings.skills.clear(),
                "custom baseline" => {
                    write(&skill.join("SKILL.md"), b"other skill").unwrap();
                    write(
                        &skill.join(".inkscape-mcp-upstream/SKILL.md"),
                        b"other skill",
                    )
                    .unwrap();
                }
                "extra" => write(&skill.join("drawing.svg"), b"artwork").unwrap(),
                "empty directory" => mkdir(&skill.join("private")).unwrap(),
                "linked" => {
                    fs::remove_file(skill.join("SKILL.md")).unwrap();
                    symlink(
                        skill.join(".inkscape-mcp-upstream/SKILL.md"),
                        skill.join("SKILL.md"),
                    )
                    .unwrap();
                }
                _ => unreachable!(),
            }
            let plan = f.inspect().unwrap();
            if scenario == "clean" {
                assert_eq!(plan.skills, [skill]);
                assert!(plan.preserved.is_empty());
            } else {
                assert_eq!(plan.preserved, [skill], "{scenario}");
                assert!(plan.skills.is_empty(), "{scenario}");
            }
        }
    }

    #[test]
    fn a_disconnected_legacy_profile_keeps_its_skill_outside_the_removal_plan() {
        let mut f = Fixture::new();
        let other = f.home.join("old-codex");
        let config = other.join("config.toml");
        let skill = other.join("skills/inkscape-mcp");
        let current = f.add_skill();
        f.settings.skills.push(skill.clone());
        write_json(
            &f.root.join("installation-last.json"),
            &json!({"changes":[{"destination":config}]}),
        )
        .unwrap();
        assert_eq!(f.inspect().err().unwrap(), OTHER_PROFILE);
        client_profiles::detached(&f.root, &config).unwrap();
        let plan = f.inspect().unwrap();
        assert_eq!(plan.skills, vec![current]);
        assert_eq!(plan.preserved, vec![skill]);
        assert!(!other.exists());
        f.settings.skills[1] = f.home.join("unrelated/skills/inkscape-mcp");
        assert_eq!(f.inspect().err().unwrap(), OTHER_PROFILE);
    }

    #[test]
    fn another_profile_save_cannot_hide_a_registration_without_a_skill() {
        let f = Fixture::new();
        let other = f.home.join("earlier codex/config.toml");
        let active = f.codex.join("config.toml");
        client_profiles::remember(&f.root, std::iter::once(&other)).unwrap();
        client_profiles::remember(&f.root, std::iter::once(&active)).unwrap();
        let recent = f.root.join("installation-prepared.json");
        write_json(
            &recent,
            &json!({"observations":{active.to_str().unwrap():null}}),
        )
        .unwrap();
        assert_eq!(f.inspect().err().unwrap(), OTHER_PROFILE);
        client_profiles::detached(&f.root, &other).unwrap();
        assert!(f.inspect().is_ok());
        client_profiles::remember(&f.root, std::iter::once(&other)).unwrap();
        assert_eq!(f.inspect().err().unwrap(), OTHER_PROFILE);
        assert!(!other.exists());
    }

    #[test]
    fn missing_profiles_are_allowed_but_conflicting_paths_and_invalid_records_are_not() {
        let mut f = Fixture::new();
        let record = f.root.join("backups/legacy-configuration/clients.json");
        for value in [json!(["other"]), json!(["codex", "codex"]), json!({})] {
            write_json(&record, &value).unwrap();
            assert!(f.inspect().is_err());
        }
        write_json(&record, &json!(["codex"])).unwrap();
        assert!(f.inspect().unwrap().bindings.is_empty());
        f.settings
            .skills
            .push(f.home.join("old/skills/inkscape-mcp"));
        assert!(f.inspect().is_err());
        f.settings.skills.clear();
        for name in ["installation-last.json", "installation-prepared.json"] {
            write_json(
                &f.root.join(name),
                &json!({"changes":[{"destination":f.home.join("old/config.toml")}]}),
            )
            .unwrap();
            assert!(f.inspect().is_err());
            fs::remove_file(f.root.join(name)).unwrap();
        }
    }

    #[test]
    fn invalid_or_linked_profile_is_not_an_absent_client_and_errors_exclude_contents() {
        let f = Fixture::new();
        let path = f.codex.join("config.toml");
        write(&path, b"SECRET = 'bad").unwrap();
        assert!(!f.inspect().err().unwrap().contains("SECRET"));
        fs::remove_file(&path).unwrap();
        symlink(f.home.join("missing"), path).unwrap();
        assert!(f.inspect().is_err());
    }
}
