use super::{
    download::{self, Transport},
    install::*,
    instructions::{self, read},
    manifests::*,
    storage::*,
    transaction,
};
use serde_json::{Value, json};
use std::{fs, path::Path};

fn migrate_profiles(root: &Path, repo: &Path, launcher: &Path) -> Result<()> {
    // The launcher acquires update.lock during startup. Reacquire the lock
    // after its probe, before recording or changing any client registrations.
    let expected = super::installer::optional(launcher)?.ok_or("missing launcher")?;
    crate::client_management::probe(
        &mut std::process::Command::new(launcher),
        std::time::Duration::from_secs(30),
    )
    .map_err(|e| e.to_string())?;
    let _lock = Lock::acquire(root)?;
    if super::installer::optional(launcher)? != Some(expected) {
        return Err("Launcher changed during migration. Review the installation again.".into());
    }
    crate::client_management::migrate_bindings(repo, launcher, |config| {
        super::client_profiles::remember(root, std::iter::once(config))
    })
    .map_err(|e| e.to_string())
}

pub fn migrate(root: &Path, repo: &Path, channel: &str) -> Result<Value> {
    if !matches!(channel, "stable" | "prerelease") {
        return Err("invalid channel".into());
    }
    if root.starts_with(repo) || repo.starts_with(root) {
        return Err(
            "permanent installation must be separate from the source/ready checkout".into(),
        );
    }
    mkdir(root)?;
    let lock = Lock::acquire(root)?;
    if root.join("active.json").exists() {
        let settings: Settings = super::storage::json(&root.join("settings.json"))?;
        if settings.legacy_skill_owner != repo {
            return Err("installation already belongs to another migration source".into());
        }
        transaction::recover(root, &settings)?;
        let selected = selector(root)?;
        probe(root, &selected.current, &settings)?;
        let launcher = root.join("bin/inkscape-mcp-launcher");
        drop(lock);
        migrate_profiles(root, repo, &launcher)?;
        let mut result = installation_report(root, &selected);
        result["client_reconnect_required"] = json!(true);
        return Ok(result);
    }
    for name in [
        "bin",
        "runtime",
        "instructions",
        "staging",
        "backups",
        "history",
    ] {
        mkdir(&root.join(name))?;
    }
    let (package, settings) = import_settings(repo)?;
    if root.starts_with(&package)
        || package.starts_with(root)
        || std::env::split_paths(std::ffi::OsStr::new(
            &settings.environment["INKSCAPE_MCP_WORKSPACE_ROOTS"],
        ))
        .any(|workspace| root.starts_with(&workspace) || workspace.starts_with(root))
    {
        return Err(
            "installation must not overlap the runtime package or drawing workspace".into(),
        );
    }
    let backup = root.join("backups/legacy-configuration");
    mkdir(&backup)?;
    for name in ["setup.conf", "sentry.conf", "clients.json"] {
        let source = repo.join(".inkscape-mcp-local").join(name);
        if source.exists() {
            write(&backup.join(name), &read(&source, 8192)?)?;
        }
    }

    if !backup.join("clients.json").exists() {
        write_json(&backup.join("clients.json"), &Vec::<String>::new())?;
    }
    let metadata: Value = super::storage::json(&package.join("libexec/inkscape-mcp/package.json"))?;
    if metadata["update_contract"]["text_interface"] != TEXT_INTERFACE
        || metadata["update_contract"]["helper_protocol"] != HELPER_PROTOCOL
    {
        return Err("selected package predates independent updates; build/select a current package with source setup, then migrate".into());
    }
    let inventory = read(&package.join("FILES.json"), 2 * 1024 * 1024)?;
    let runtime = RuntimeManifest {
        format: FORMAT,
        distribution_tag: "local".into(),
        build_id: metadata["build_info"]["build_id"]
            .as_str()
            .ok_or("runtime build identity missing")?
            .into(),
        source_revision: metadata["build_info"]["revision"]
            .as_str()
            .ok_or("runtime revision missing")?
            .into(),
        os: std::env::consts::OS.into(),
        architecture: std::env::consts::ARCH.into(),
        minimum_os_major: 15,
        text_interface: TEXT_INTERFACE,
        helper_protocol: HELPER_PROTOCOL,
        launcher_minimum: LAUNCHER_VERSION,
        asset: Asset {
            name: "local-runtime.tar.gz".into(),
            identity: FileIdentity::of(&inventory),
        },
    };
    stage_runtime(root, &package, &runtime)?;
    let files = instructions::default_files();
    let manifest = instructions::manifest("migration", &files);
    let bundle = root.join("staging/initial-instructions");
    mkdir(&bundle)?;
    for (name, bytes) in files {
        let target = bundle.join(name);
        mkdir(target.parent().unwrap())?;
        write(&target, &bytes)?;
    }
    write_json(&bundle.join("manifest.json"), &manifest)?;
    stage_instructions(root, &bundle, &manifest)?;
    let selector = Selector {
        format: FORMAT,
        current: Pair {
            runtime,
            instructions: manifest,
            tag: "local".into(),
        },
        previous: None,
        channel: channel.into(),
    };
    doctor(root, &selector.current, &settings)?;
    probe(root, &selector.current, &settings)?;
    // Permanent binary is independent of the selected runtime. Copy only our own executable.
    let executable = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let target = root.join("bin/inkscape-mcp-launcher");
    write(&target, &read(&executable, 128 * 1024 * 1024)?)?;
    fs::set_permissions(
        &target,
        fs::metadata(&executable)
            .map_err(|e| e.to_string())?
            .permissions(),
    )
    .map_err(|e| e.to_string())?;
    write_json(
        &root.join("bootstrap.json"),
        &bootstrap_identity(&read(&executable, 128 * 1024 * 1024)?),
    )?;
    // CLI entry point is another native copy; no wrapper executing downloaded scripts.
    let entry = root.join("bin/inkscape-mcp");
    write(&entry, &read(&executable, 128 * 1024 * 1024)?)?;
    fs::set_permissions(
        &entry,
        fs::metadata(&executable)
            .map_err(|e| e.to_string())?
            .permissions(),
    )
    .map_err(|e| e.to_string())?;
    let app = package.join("management/Inkscape MCP Manager.app");
    if app.exists() {
        copy_tree(
            &app,
            &root.join("Inkscape MCP Manager.app"),
            16 * 1024 * 1024,
        )?;
    }
    write_json(&root.join("settings.json"), &settings)?;
    write_json(&root.join("active.json"), &selector)?;
    drop(lock);
    migrate_profiles(root,repo,&target).map_err(|e|format!("installation staged; client migration failed: {e}; retry binding migration with the client manager"))?;
    let mut result = installation_report(root, &selector);
    result["launcher_path"] = json!(target);
    result["cli_path"] = json!(entry);
    result["client_reconnect_required"] = json!(true);
    result["skill_reload_required"] = json!(false);
    Ok(result)
}
#[derive(Clone, Copy)]
pub enum Component {
    Instructions,
    Runtime,
    Both,
}
// Published instruction assets normally carry a commit SHA. Also support
// independently versioned text bundles without ordering arbitrary labels.
fn text_release<'a>(instructions: &'a InstructionManifest, distribution: &'a str) -> &'a str {
    if download::distribution_version(&instructions.version).is_some() {
        &instructions.version
    } else {
        distribution
    }
}

enum ComponentChoice {
    Keep(String),
    Replace(String),
    Manual,
}

impl ComponentChoice {
    fn changes(&self) -> bool {
        matches!(self, Self::Replace(_))
    }

    fn plan(&self, from: &str, target: &str) -> Value {
        let reason = match self {
            Self::Keep(reason) | Self::Replace(reason) => reason.as_str(),
            Self::Manual => "Local build. Select a version with --release to replace it.",
        };
        let mut row = json!({
            "from":from, "to":if self.changes() { target } else { from },
            "changes":self.changes(), "reason":reason
        });
        if matches!(self, Self::Manual) {
            row["manual_update"] = json!(true);
        }
        row
    }

    fn instruction_plan(&self, from: &InstructionManifest, target: &InstructionManifest) -> Value {
        let mut row = self.plan(&from.version, &target.version);
        row["from_content"] = json!(from.content_id);
        row["to_content"] = json!(if self.changes() {
            &target.content_id
        } else {
            &from.content_id
        });
        row
    }
}

fn choose_component(
    requested: bool,
    differs: bool,
    installed: Option<&str>,
    candidate: &str,
    explicit: bool,
) -> ComponentChoice {
    use ComponentChoice::{Keep, Manual, Replace};
    if !requested {
        return Keep("Not selected".into());
    }
    if !differs {
        return Keep("Already installed".into());
    }
    // A signed local candidate may come from a revision ahead of every release.
    // Only an explicitly selected release may replace it, even in a mixed pair.
    if installed == Some("local-candidate") {
        return if explicit {
            Replace("Explicit replacement of a local build".into())
        } else {
            Manual
        };
    }
    // Older signed Managers recorded only "bundled". This is a published
    // build of unknown age, unlike an explicitly local development checkout.
    let Some(installed) = installed.filter(|tag| *tag != "bundled") else {
        return if explicit {
            Replace("Explicit replacement of an unknown installed release".into())
        } else {
            Keep(
                "Installed release unknown. To replace it, select a version with --release.".into(),
            )
        };
    };
    if let Some(baseline) = download::distribution_version(installed) {
        let Some(target) = download::distribution_version(candidate) else {
            let reason = format!("Cannot compare {candidate} with installed {installed}");
            return if explicit {
                Replace(reason)
            } else {
                Keep(reason)
            };
        };
        if target < baseline {
            return if explicit {
                Replace(format!(
                    "Explicit downgrade from {installed} to {candidate}"
                ))
            } else {
                Keep(format!("Installed {installed} is newer than {candidate}"))
            };
        }
    }
    // Unpublished builds and unfinished updates of the same tag can differ.
    Replace("Update available".into())
}

fn component_plan(
    current: &Pair,
    instructions_from: Option<&str>,
    manifest: &ReleaseManifest,
    component: Component,
    channel: &str,
    explicit: bool,
) -> Result<(Pair, Value)> {
    let runtime = choose_component(
        !matches!(component, Component::Instructions),
        manifest.runtime.build_id != current.runtime.build_id,
        Some(&current.runtime.distribution_tag),
        &manifest.runtime.distribution_tag,
        explicit,
    );
    let instructions = choose_component(
        !matches!(component, Component::Runtime),
        manifest.instructions.content_id != current.instructions.content_id,
        instructions_from,
        text_release(&manifest.instructions, &manifest.tag),
        explicit,
    );
    let mut pair = current.clone();
    if runtime.changes() {
        pair.runtime = manifest.runtime.clone();
    }
    if instructions.changes() {
        pair.instructions = manifest.instructions.clone();
    }
    if pair.runtime.text_interface != pair.instructions.text_interface {
        return Err("selected runtime and instructions are incompatible; request a compatible combined update".into());
    }
    if runtime.changes() || instructions.changes() {
        pair.tag = manifest.tag.clone();
    }
    let plan = json!({
        "channel":channel, "release":manifest.tag,
        "runtime":runtime.plan(&current.runtime.build_id, &manifest.runtime.build_id),
        "instructions":instructions.instruction_plan(&current.instructions, &manifest.instructions),
    });
    Ok((pair, plan))
}

fn pending_transaction(root: &Path) -> bool {
    [
        "installation-journal.json",
        "transaction.json",
        "manager-journal.json",
    ]
    .iter()
    .any(|name| root.join(name).exists() || root.join(name).is_symlink())
}
/// Startup discovery has no write lock, recovery or settings dependency on a fresh
/// profile. The Manager supplies its sealed offline component metadata.
pub fn check_bundled(
    root: &Path,
    transport: &impl Transport,
    bundle: &Path,
    channel: &str,
    os_major: u32,
) -> Result<Value> {
    if root.join("active.json").exists() || root.join("active.json").is_symlink() {
        return update(
            root,
            transport,
            Component::Both,
            true,
            Some(channel),
            None,
            os_major,
        );
    }
    if pending_transaction(root) {
        return Err("Recover the interrupted installation before checking updates.".into());
    }
    let metadata: Value = super::storage::json(&bundle.join("offline-components.json"))?;
    let runtime = metadata["runtime_build"]
        .as_str()
        .filter(|v| identifier(v))
        .ok_or("bundled runtime identity is missing")?;
    let text = instructions::Instructions::load(&bundle.join("instructions"))?;
    let baseline = metadata["distribution"].as_str().unwrap_or("development");
    let runtime_release = match metadata.get("runtime_distribution") {
        Some(tag) => tag
            .as_str()
            .filter(|tag| identifier(tag))
            .ok_or("invalid bundled runtime distribution")?,
        None => baseline,
    };
    let manifest = download::discover_compatible(transport, channel, None, os_major)?;
    let runtime_choice = choose_component(
        true,
        manifest.runtime.build_id != runtime,
        Some(runtime_release),
        &manifest.runtime.distribution_tag,
        false,
    );
    let text_choice = choose_component(
        true,
        manifest.instructions.content_id != text.manifest.content_id,
        Some(text_release(&text.manifest, baseline)),
        text_release(&manifest.instructions, &manifest.tag),
        false,
    );
    if root.join("active.json").exists()
        || root.join("active.json").is_symlink()
        || pending_transaction(root)
    {
        return Err("installation changed during release discovery; check again".into());
    }
    Ok(json!({
        "baseline":"bundled", "update_available":runtime_choice.changes() || text_choice.changes(),
        "available":{"distribution":manifest.tag,"runtime_build":manifest.runtime.build_id,"instructions_version":manifest.instructions.version},
        "plan":{
            "release":manifest.tag,"channel":channel,
            "runtime":runtime_choice.plan(runtime, &manifest.runtime.build_id),
            "instructions":text_choice.instruction_plan(&text.manifest, &manifest.instructions),
        },
        "client_reconnect_required":false,"skill_reload_required":false
    }))
}
pub fn update(
    root: &Path,
    transport: &impl Transport,
    component: Component,
    check: bool,
    channel: Option<&str>,
    version: Option<&str>,
    os_major: u32,
) -> Result<Value> {
    update_reviewed(
        root, transport, component, check, channel, version, os_major, None,
    )
}
#[allow(clippy::too_many_arguments)]
pub fn update_reviewed(
    root: &Path,
    transport: &impl Transport,
    component: Component,
    check: bool,
    channel: Option<&str>,
    version: Option<&str>,
    os_major: u32,
    review: Option<&str>,
) -> Result<Value> {
    if !root.join("active.json").exists()
        && !root.join("active.json").is_symlink()
        && !pending_transaction(root)
    {
        return Err("No MCP runtime is installed in the selected folder. Choose Install first, or select an existing MCP installation. The Codex settings folder is not an MCP installation.".into());
    }
    let lock = if check {
        None
    } else {
        Some(Lock::acquire(root)?)
    };
    if !check {
        super::installer::recover_before_launch(root)?;
    }
    let settings: Settings = super::storage::json(&root.join("settings.json"))?;
    settings.validate()?;
    if !check {
        transaction::recover(root, &settings)?;
    }
    let before = selector(root)?;
    let channel = channel.unwrap_or(&before.channel);
    #[derive(serde::Serialize, PartialEq)]
    struct Observations {
        bootstrap: Option<FileIdentity>,
        binaries: [Option<FileIdentity>; 2],
        launchable: bool,
        manager: Option<FileIdentity>,
        instructions: Option<String>,
    }
    let observations = || -> Result<_> {
        let [launcher, alias] = BOOTSTRAP_BINARIES;
        Ok(Observations {
            bootstrap: super::installer::optional(&root.join("bootstrap.json"))?,
            binaries: [
                super::installer::optional(&root.join(launcher))?,
                super::installer::optional(&root.join(alias))?,
            ],
            launchable: bootstrap_executable(root),
            manager: super::installer::optional(&root.join("manager-last.json"))?,
            instructions: match component {
                Component::Runtime => None,
                _ => transaction::instruction_release(root, &before),
            },
        })
    };
    let observed = observations()?;
    // Older installations have no bootstrap.json. Still bind both executable
    // files to the review, and use discovery's full validation when recorded.
    if !check
        && (!observed.launchable
            || observed.bootstrap.is_some()
                && installation_report(root, &before)["bootstrap_damaged"] == true)
    {
        return Err("Repair the installed launcher before updating components.".into());
    }
    // Discovery and downloads may take minutes. Keep the old selection usable
    // until verified bytes are ready and the complete baseline is checked again.
    drop(lock);
    let manifest = download::discover_compatible(transport, channel, version, os_major)?;
    let reviewed_plan = |explicit| -> Result<_> {
        let (pair, plan) = component_plan(
            &before.current,
            observed.instructions.as_deref(),
            &manifest,
            component,
            channel,
            explicit,
        )?;
        let review_id = FileIdentity::of(
            &serde_json::to_vec(&json!({
                "before":before, "settings":settings, "plan":plan,
                "target":pair, "manifest":manifest, "observed":observed,
            }))
            .map_err(|e| e.to_string())?,
        )
        .sha256;
        Ok((pair, plan, review_id))
    };
    // AppKit pins an automatic review with --release. The pin alone must never
    // authorize a downgrade. An explicit CLI review must match its own plan.
    let mut request = reviewed_plan(version.is_some() && review.is_none())?;
    if let Some(expected) = review {
        if request.2 != expected && version.is_some() {
            request = reviewed_plan(true)?;
        }
        if request.2 != expected {
            return Err(
                "The reviewed update changed. Check and review again before applying.".into(),
            );
        }
    }
    let (pair, plan, review_id) = request;
    let changed = pair != before.current;
    let text_bytes = if !check && pair.instructions != before.current.instructions {
        eprintln!(
            "Downloading and validating instruction bundle {}…",
            pair.instructions.version
        );
        Some(download::asset(
            transport,
            &manifest.tag,
            &manifest.instruction_asset,
        )?)
    } else {
        None
    };
    let runtime_bytes = if !check && pair.runtime != before.current.runtime {
        eprintln!(
            "Downloading and validating runtime {}…",
            pair.runtime.build_id
        );
        Some(download::asset(
            transport,
            &pair.runtime.distribution_tag,
            &pair.runtime.asset,
        )?)
    } else {
        None
    };

    let _lock = if check {
        None
    } else {
        Some(Lock::acquire(root)?)
    };
    if pending_transaction(root)
        || selector(root)? != before
        || super::storage::json::<Settings>(&root.join("settings.json"))? != settings
        || observations()? != observed
    {
        return Err(
            "installation changed during release discovery or download; check again".into(),
        );
    }
    settings.validate()?;
    if check || !changed {
        let mut result = installation_report(root, &before);
        result["available"] = json!({"distribution":manifest.tag,"runtime_build":manifest.runtime.build_id,"runtime_revision":manifest.runtime.source_revision,"instructions_version":manifest.instructions.version,"instructions_content":manifest.instructions.content_id});
        result["update_available"] = json!(changed);
        result["client_reconnect_required"] = json!(false);
        result["skill_reload_required"] = json!(false);
        result["plan"] = plan;
        result["review_id"] = json!(review_id);
        if check {
            return Ok(result);
        }
        if channel != before.channel {
            let mut selected = before.clone();
            selected.channel = channel.into();
            write_json(&root.join("active.json"), &selected)?;
            result["channel"] = json!(channel);
        }
        result["changed"] = json!(false);

        return Ok(result);
    }
    let temporary = tempfile::Builder::new()
        .prefix("update-")
        .tempdir_in(root.join("staging"))
        .map_err(|e| e.to_string())?;
    let stage = temporary.path();
    if let Some(bytes) = text_bytes {
        let archive = stage.join("instructions.tar.gz");
        write(&archive, &bytes)?;
        drop(bytes);
        super::archive::extract(&archive, stage, Path::new("inkscape-mcp-instructions"))
            .map_err(|e| e.to_string())?;
        stage_instructions(
            root,
            &stage.join("inkscape-mcp-instructions"),
            &pair.instructions,
        )?;
    }
    if let Some(bytes) = runtime_bytes {
        let archive = stage.join("runtime.tar.gz");
        write(&archive, &bytes)?;
        drop(bytes);
        super::archive::extract(&archive, stage, Path::new("inkscape-mcp-macos-arm64"))
            .map_err(|e| e.to_string())?;
        stage_runtime(root, &stage.join("inkscape-mcp-macos-arm64"), &pair.runtime)?;
    } else {
        // A separately installed Manager may be using this retained runtime for
        // the first time. Its own receipt is required before doctor can run.
        authorize_candidate(root, &pair)?;
    }
    eprintln!("Checking candidate STDIO/workspace and preparing skill merges…");
    let after = Selector {
        format: FORMAT,
        current: pair,
        previous: Some(before.current.clone()),
        channel: channel.into(),
    };
    doctor(root, &after.current, &settings)?;
    let activation = transaction::activate(root, before, after.clone(), &settings, None)?;
    let changed = activation.changed;
    let mut result = installation_report(root, &after);
    result["plan"] = plan;
    result["changed"] = json!(changed);
    result["client_reconnect_required"] = json!(changed);
    result["skill_reload_required"] = json!(activation.skills_changed);
    result["skipped_skills"] = json!(activation.skipped_skills);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_order_handles_numeric_versions_and_prereleases() {
        let newer_release = |candidate, baseline| {
            choose_component(true, true, Some(baseline), candidate, false).changes()
        };
        assert!(newer_release("v0.1.10", "v0.1.9"));
        assert!(!newer_release("v0.1.7", "v0.1.8"));
        assert!(!newer_release("v1.0.0-beta.1", "v1.0.0"));
        assert!(newer_release("v1.0.0", "v1.0.0-beta.1"));
        assert!(newer_release("v1.0.0", "v1.0.0"));
        assert!(!choose_component(true, true, None, "v1.1.1", false).changes());
    }

    #[test]
    fn local_candidate_needs_a_manual_release_only_when_selected_and_different() {
        let candidate = "v0.1.12";
        let local = Some("local-candidate");
        let choice = choose_component(true, true, local, candidate, false);
        assert!(matches!(choice, ComponentChoice::Manual));
        assert!(choose_component(true, true, local, candidate, true).changes());
        for (requested, differs) in [(false, true), (true, false)] {
            for explicit in [false, true] {
                assert!(matches!(
                    choose_component(requested, differs, local, candidate, explicit),
                    ComponentChoice::Keep(_)
                ));
            }
        }
    }

    #[test]
    fn unknown_bundled_release_needs_explicit_selection_when_identifiers_change() {
        let candidate = "v1.1.0";
        let choice = choose_component(true, true, Some("bundled"), candidate, false);
        assert!(matches!(choice, ComponentChoice::Keep(reason) if reason.contains("--release")));
        assert!(choose_component(true, true, Some("bundled"), candidate, true).changes());
        assert!(!choose_component(true, false, Some("bundled"), candidate, true).changes());
        for origin in ["local", "development"] {
            assert!(choose_component(true, true, Some(origin), candidate, false).changes());
        }
    }
}
