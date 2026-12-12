//! Fixed native first-install operations. Discovery never executes existing bindings.
//! Prepared changes are identity-bound; a durable journal compensates interrupted writes.
use super::{
    install::*,
    instructions::{self, guarded, read},
    manifests::*,
    storage::*,
    transaction,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

mod history;
mod receipt;
mod saved_settings;

/// A committed wizard upgrade has no component transaction in history/.
pub(super) fn verified_wizard_install(root: &Path, selected: &Selector) -> bool {
    history::wizard_record(root, selected).is_some()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub package: PathBuf,
    pub instructions: PathBuf,
    pub workspace: PathBuf,
    pub inkscape: PathBuf,
    pub clients: Vec<String>,
    #[serde(default)]
    pub install_skills: bool,
    #[serde(default)]
    pub legacy_source: Option<PathBuf>,
    pub channel: String,
    #[serde(default)]
    pub configure_only: bool,
    #[serde(default)]
    pub repair_only: bool,
    #[serde(default)]
    pub expect_installed: Option<bool>,
    #[serde(default)]
    pub expected_connected: Vec<String>,
    #[serde(default)]
    pub workspace_changed: bool,
    #[serde(default)]
    pub inkscape_changed: bool,
}

impl Request {
    fn keep_registration(&self, name: &str, status: &str) -> Result<bool> {
        if status != "selected" && self.expected_connected.iter().any(|client| client == name) {
            return Err(format!(
                "{name} connection changed since inspection. Inspect it again before continuing."
            ));
        }
        Ok(self.configure_only && status == "selected")
    }
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Change {
    pub(super) destination: PathBuf,
    pub(super) before: Option<FileIdentity>,
    pub(super) after: FileIdentity,
    pub(super) mode: u32,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Prepared {
    format: u32,
    id: String,
    changes: Vec<Change>,
    selector: Selector,
    // Only the reviewed preparation carries these guards. Keep the recovery journal
    // readable by the permanent launcher that this operation deliberately preserves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    retained: Option<ConfigurationReview>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    repair: Option<RepairReview>,
    #[serde(default)]
    observations: BTreeMap<PathBuf, Option<FileIdentity>>,
    #[serde(default)]
    skills: BTreeMap<PathBuf, BTreeMap<String, FileIdentity>>,
    #[serde(default)]
    missing_sources: Vec<PathBuf>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigurationReview {
    baseline: RetainedInstallation,
    inkscape: PathBuf,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RepairReview {
    // Both launcher copies matter even when only one of them will change.
    baseline: BTreeMap<String, Option<(FileIdentity, u32)>>,
    launcher: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    receipt: Option<receipt::Review>,
    inkscape: PathBuf,
}

const UNAVAILABLE: &str = "Manager could not verify the installed runtime, instructions or settings. Repair cannot safely replace them. Restore a verified backup or choose another installation.";

fn repair_baseline(root: &Path) -> Result<BTreeMap<String, Option<(FileIdentity, u32)>>> {
    if [
        "installation-journal.json",
        "transaction.json",
        "manager-journal.json",
    ]
    .iter()
    .any(|name| present(&root.join(name)))
    {
        return Err("Recover the interrupted installation before repairing it.".into());
    }
    ["active.json", "settings.json", "bootstrap.json"]
        .into_iter()
        .chain(BOOTSTRAP_BINARIES)
        .map(|name| {
            let path = root.join(name);
            let file = match optional(&path)? {
                Some(identity) => Some((identity, file_mode(&path)?)),
                None => None,
            };
            Ok((name.to_owned(), file))
        })
        .collect()
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RetainedInstallation {
    active: FileIdentity,
    settings: FileIdentity,
    bootstrap: Option<FileIdentity>,
    launcher: FileIdentity,
    clients: Option<FileIdentity>,
}

fn retained_installation(root: &Path) -> Result<RetainedInstallation> {
    if [
        "installation-journal.json",
        "transaction.json",
        "manager-journal.json",
    ]
    .iter()
    .any(|name| present(&root.join(name)))
    {
        return Err("Recover the interrupted installation before configuring clients.".into());
    }
    let required = |name: &str| {
        optional(&root.join(name))?
            .ok_or_else(|| format!("Missing {name}. Repair this installation first."))
    };
    let launcher = required("bin/inkscape-mcp-launcher")?;
    if required("bin/inkscape-mcp")? != launcher || !bootstrap_executable(root) {
        return Err("The installed launcher needs repair before configuring clients.".into());
    }
    Ok(RetainedInstallation {
        active: required("active.json")?,
        settings: required("settings.json")?,
        bootstrap: optional(&root.join("bootstrap.json"))?,
        launcher,
        clients: optional(&root.join("backups/legacy-configuration/clients.json"))?,
    })
}

fn present(path: &Path) -> bool {
    path.exists() || path.is_symlink()
}
pub(super) fn optional(path: &Path) -> Result<Option<FileIdentity>> {
    if !present(path) {
        return Ok(None);
    }
    guarded(path)?;
    if !path.is_file() {
        return Err("installation destination must be a regular file".into());
    }
    Ok(Some(FileIdentity::of(&read(path, 128 * 1024 * 1024)?)))
}
impl Prepared {
    fn changes_selection(&self, root: &Path) -> bool {
        let active = root.join("active.json");
        self.changes
            .iter()
            .any(|change| change.destination == active)
    }
}

fn verify_observations(root: &Path, plan: &Prepared) -> Result<()> {
    if let Some(repair) = &plan.repair
        && (plan.retained.is_some()
            || !plan.observations.is_empty()
            || !plan.skills.is_empty()
            || !plan.missing_sources.is_empty()
            || repair_baseline(root)? != repair.baseline
            || selector(root)? != plan.selector
            || (!repair.launcher
                && receipt::inspect(root, &plan.selector.current)? != repair.receipt)
            || (repair.launcher && repair.receipt.is_some())
            || plan.changes.iter().any(|change| {
                change.destination != root.join("settings.json")
                    && !(repair.launcher
                        && BOOTSTRAP_BINARIES
                            .into_iter()
                            .chain(["bootstrap.json"])
                            .any(|name| change.destination == root.join(name)))
            }))
    {
        return Err("The installation changed after repair review. Review again.".into());
    }
    if let Some(retained) = &plan.retained
        && (retained_installation(root)? != retained.baseline
            || selector(root)? != plan.selector
            || plan.changes.iter().any(|change| {
                [
                    "active.json",
                    "bootstrap.json",
                    "bin/inkscape-mcp",
                    "bin/inkscape-mcp-launcher",
                ]
                .iter()
                .any(|name| change.destination == root.join(name))
            }))
    {
        return Err("installation changed after review; prepare again".into());
    }
    for (path, expected) in &plan.observations {
        if optional(path)? != *expected {
            return Err("client configuration changed after review; prepare again".into());
        }
    }
    for (path, expected) in &plan.skills {
        let actual = if present(path) {
            inventory(path, 16 * 1024 * 1024)?
        } else {
            BTreeMap::new()
        };
        if actual != *expected {
            return Err("skill changed after review; prepare again".into());
        }
    }
    if plan.missing_sources.iter().any(|p| present(p)) {
        return Err("previous source reappeared after review; select and verify it".into());
    }
    Ok(())
}
fn ancestor(path: &Path) -> Result<()> {
    if !path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err("installation paths must be absolute without parent traversal".into());
    }
    let existing = path
        .ancestors()
        .find(|p| present(p))
        .ok_or("installation parent missing")?;
    guarded(existing)
}
// Inkscape is a user-selected external prerequisite, not managed writable state.
// macOS /Applications is normally root:admin and group-writable. Keep that precise
// system exception separate from the stricter package/state/workspace guards.
pub(super) fn external_engine(path: &Path) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    if !path.is_absolute() {
        return Err("Inkscape path must be absolute".into());
    }
    let mut current = PathBuf::new();
    for part in path.components() {
        if matches!(
            part,
            std::path::Component::ParentDir | std::path::Component::CurDir
        ) {
            return Err("unsafe Inkscape path".into());
        }
        current.push(part);
        let meta = fs::symlink_metadata(&current).map_err(|e| e.to_string())?;
        let applications = cfg!(target_os = "macos")
            && current == Path::new("/Applications")
            && meta.uid() == 0
            && meta.gid() == 80
            && meta.is_dir();
        if meta.file_type().is_symlink()
            || (meta.uid() != 0 && meta.uid() != unsafe { libc::geteuid() })
            || meta.mode() & 0o002 != 0
            || meta.mode() & 0o020 != 0 && !applications && meta.mode() & 0o1000 == 0
        {
            return Err("unsafe Inkscape prerequisite path".into());
        }
    }
    let meta = fs::metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.mode() & 0o111 == 0 {
        return Err("choose an executable Inkscape prerequisite".into());
    }
    Ok(())
}
fn bindings() -> Result<Vec<crate::client_management::InstallationBinding>> {
    crate::client_management::installation_bindings().map_err(|e| e.to_string())
}
fn client_available(name: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths).any(|p| {
            use std::os::unix::fs::PermissionsExt;
            p.join(name)
                .metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
    }) || [
        PathBuf::from("/Applications"),
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Applications"),
    ]
    .iter()
    .any(|p| {
        p.join(if name == "codex" {
            "Codex.app"
        } else {
            "Claude.app"
        })
        .is_dir()
    })
}
/// Safe metadata only: client environment and saved monitoring values never leave Rust.
pub(super) fn saved_engine(settings: &Settings) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    std::env::split_paths(std::ffi::OsStr::new(settings.environment.get("PATH")?))
        .map(|directory| directory.join("inkscape"))
        .find(|path| {
            fs::metadata(path)
                .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        })
}
fn repair_missing_engine(settings: &mut Settings, chosen: &Path) -> Result<()> {
    if saved_engine(settings).is_none() {
        let parent = chosen.parent().ok_or("missing Inkscape directory")?;
        let paths = std::iter::once(parent.to_path_buf()).chain(
            settings
                .environment
                .get("PATH")
                .into_iter()
                .flat_map(|value| std::env::split_paths(std::ffi::OsStr::new(value))),
        );
        let path = std::env::join_paths(paths)
            .map_err(|_| "Inkscape directory cannot be represented in PATH")?;
        settings.environment.insert(
            "PATH".into(),
            path.into_string()
                .map_err(|_| "invalid Inkscape directory")?,
        );
    }
    settings.validate()
}
/// The coordinator's error report cannot overwrite this independent recovery fact.
pub(super) fn manager_recovery_complete(root: &Path) -> bool {
    if present(&root.join("manager-journal.json")) {
        return false;
    }
    let (Ok(receipt), Ok(prepared)) = (
        super::storage::json::<Value>(&root.join("manager-recovery.json")),
        super::storage::json::<Value>(&root.join("manager-prepared.json")),
    ) else {
        return false;
    };
    let last = root.join("manager-last.json");
    if present(&last) {
        // An unreadable commit cannot establish that an older recovery still applies.
        let Some((bytes, _)) = history::record(&last, 2 * 1024 * 1024) else {
            return false;
        };
        let Ok(committed) = serde_json::from_slice::<Value>(&bytes) else {
            return false;
        };
        if committed["id"] == receipt["preparation_id"] {
            return false;
        }
    }
    receipt["state"] == "recovered"
        && receipt["preparation_id"].as_str().is_some()
        && receipt["preparation_id"] == prepared["id"]
}
fn verified_profile(root: &Path) -> Result<(Selector, Settings)> {
    let selected = selector(root)?;
    let settings: Settings = super::storage::json(&root.join("settings.json"))?;
    settings.validate()?;
    validate_pair(root, &selected.current)?;
    Ok((selected, settings))
}

fn usable_engine(root: &Path, settings: &Settings) -> Option<PathBuf> {
    saved_engine(settings).filter(|path| !path.starts_with(root) && external_engine(path).is_ok())
}

fn launcher_needs_repair(report: &Value) -> bool {
    report["bootstrap_damaged"] == true || !report["launcher_build"].is_string()
}

// Repair keeps every saved root, including folders beyond the first one
// shown in setup. Use the same read-only access checks as connection-check.
fn check_repair_workspaces(root: &Path, settings: &Settings) -> Result<()> {
    check_workspace_overlap(root, settings)?;
    for path in std::env::split_paths(&settings.environment["INKSCAPE_MCP_WORKSPACE_ROOTS"]) {
        if guarded(&path).is_err()
            || !file_mode(&path).is_ok_and(|mode| mode & 0o500 == 0o500)
            || fs::read_dir(&path).is_err()
        {
            return Err(format!(
                "Restore access to the saved SVG folder {} and choose Recover / retry before repairing the connection.",
                path.display()
            ));
        }
    }
    Ok(())
}

fn inspect_profile(root: &Path, result: &mut Value) -> (Option<Selector>, Option<PathBuf>) {
    let installed = present(&root.join("active.json"));
    result["profile_present"] = json!(installed);
    result["repair_kind"] = Value::Null;
    if !installed
        && !["settings.json", "bootstrap.json"]
            .into_iter()
            .chain(BOOTSTRAP_BINARIES)
            .any(|name| present(&root.join(name)))
    {
        return (None, None);
    }
    let Ok((selected, settings)) = verified_profile(root) else {
        result["state"] = json!("damaged");
        result["repair_kind"] = json!("unavailable");
        result["diagnostic"] = json!(UNAVAILABLE);
        return (None, None);
    };
    let engine = usable_engine(root, &settings);
    result["installed"] = installation_report(root, &selected);
    result["saved_inkscape_missing"] = json!(engine.is_none());
    result["workspace"] =
        json!(std::env::split_paths(&settings.environment["INKSCAPE_MCP_WORKSPACE_ROOTS"]).next());
    let launcher = launcher_needs_repair(&result["installed"]);
    let receipt = !launcher
        && match receipt::inspect(root, &selected.current) {
            Ok(review) => review.is_some(),
            Err(_) => {
                result["state"] = json!("damaged");
                result["repair_kind"] = json!("unavailable");
                result["diagnostic"] = json!(UNAVAILABLE);
                return (Some(selected), engine);
            }
        };
    if (launcher || receipt || engine.is_none())
        && let Err(message) = check_repair_workspaces(root, &settings)
    {
        result["state"] = json!("damaged");
        result["repair_kind"] = json!("unavailable");
        result["diagnostic"] = json!(message);
        return (Some(selected), engine);
    }
    if launcher || receipt {
        result["repair_kind"] = json!("launcher");
        result["repair_receipt"] = json!(receipt);
    } else if engine.is_none() {
        result["repair_kind"] = json!("inkscape");
    }
    result["state"] = json!(if result["repair_kind"] == "launcher" {
        "damaged"
    } else {
        "installed"
    });
    (Some(selected), engine)
}

pub fn inspect(root: &Path) -> Result<Value> {
    ancestor(root)?;
    let mut candidates = BTreeSet::new();
    let mut clients = Vec::new();
    for crate::client_management::InstallationBinding {
        name,
        entry,
        config,
        skill,
    } in bindings()?
    {
        let (entry, error) = match entry {
            Ok(entry) => (entry, None),
            Err(error) => (None, Some(error)),
        };
        let command = entry
            .as_ref()
            .and_then(|e| e["command"].as_str())
            .map(PathBuf::from);
        let assessment = super::ownership::assess(root, entry.as_ref(), &skill);
        let candidate = (assessment.status == "existing"
            || assessment.status == "selected" && present(&root.join("active.json")))
        .then(|| assessment.source.clone())
        .flatten();
        if let Some(path) = &candidate {
            candidates.insert(path.clone());
        }
        clients.push(json!({"name": name, "profile":config.parent(), "config":config, "binding":assessment, "available":client_available(&name), "error":error, "configured": entry.is_some(), "candidate": candidate, "command_exists": command.as_ref().is_some_and(|p| p.is_file()), "foreign_binding": assessment.status == "uncertain"}));
    }
    let mut result = json!({"state":"not_installed","installation":root,"clients":clients,"candidates":candidates,"choice_required":candidates.len()>1,"manager_recovery_required":present(&root.join("manager-journal.json")),"recovery_required":present(&root.join("installation-journal.json")) || present(&root.join("transaction.json")) || present(&root.join("manager-journal.json"))});
    if let Ok(outcome) = super::storage::json::<Value>(&root.join("manager-outcome.json"))
        && let Some(error) = outcome["error"].as_str()
    {
        result["manager_update_error"] = json!(error);
    }
    result["manager_update_recovered"] = json!(manager_recovery_complete(root));
    if super::uninstall::interrupted(root)? {
        result["removal_recovery_required"] = json!(true);
        result["recovery_required"] = json!(true);
    }
    let (selection, configured_engine) = inspect_profile(root, &mut result);
    if result["state"] == "not_installed" && !candidates.is_empty() {
        result["state"] = json!("legacy_found");
    }
    result["update_history"] = if result["recovery_required"] == true {
        json!([])
    } else {
        history::recent(root, selection.as_ref())
    };
    result["inkscape"] = json!(configured_engine.or_else(|| {
        [
            "/Applications/Inkscape.app/Contents/MacOS/inkscape",
            "/usr/bin/inkscape",
        ]
        .into_iter()
        .find(|p| Path::new(p).is_file())
        .map(PathBuf::from)
    }));
    Ok(result)
}
pub fn inspect_legacy(root: &Path, source: &Path) -> Result<Value> {
    ancestor(source)?;
    let (package, settings) = import_settings(source)?;
    let mut result = inspect(root)?;
    result["state"] = json!("legacy_found");
    result["workspace"] = json!(
        std::env::split_paths(std::ffi::OsStr::new(
            &settings.environment["INKSCAPE_MCP_WORKSPACE_ROOTS"]
        ))
        .next()
        .and_then(|p| p.to_str().map(str::to_owned))
    );
    result["inkscape"] = json!(saved_engine(&settings));
    result["saved_inkscape_missing"] = json!(result["inkscape"].is_null());
    let metadata: Value =
        super::storage::json(&crate::runtime_layout::library(&package).join("package.json"))?;
    result["legacy_build"] = metadata["build_info"].clone();
    Ok(result)
}
fn skill_owned(root: &Path, skill: &Path, settings: &Settings) -> Result<bool> {
    // A later client connection must not reclaim a customized skill left by
    // an older installation at this same location.
    if !settings.skills.iter().any(|registered| registered == skill) {
        return Ok(false);
    }
    let marker = skill.join(".inkscape-mcp-owner");
    if !present(&marker) {
        return Ok(false);
    }
    let owner = String::from_utf8(read(&marker, 8192)?).map_err(|e| e.to_string())?;
    Ok(owner.trim() == root.to_string_lossy()
        || owner.trim() == settings.legacy_skill_owner.to_string_lossy())
}
fn allowed(root: &Path, destination: &Path) -> Result<bool> {
    if [
        "settings.json",
        "bootstrap.json",
        "active.json",
        "bin/inkscape-mcp",
        "bin/inkscape-mcp-launcher",
        "backups/legacy-configuration/clients.json",
    ]
    .iter()
    .any(|p| root.join(p) == destination)
    {
        return Ok(true);
    }
    binding_allowed(destination, bindings()?)
}
fn binding_allowed(
    destination: &Path,
    bindings: Vec<crate::client_management::InstallationBinding>,
) -> Result<bool> {
    for crate::client_management::InstallationBinding {
        config,
        skill,
        entry,
        ..
    } in bindings
    {
        if destination == config {
            entry?;
            return Ok(true);
        }
        if [
            "SKILL.md",
            "agents/openai.yaml",
            ".inkscape-mcp-upstream/SKILL.md",
            ".inkscape-mcp-upstream/agents/openai.yaml",
            ".inkscape-mcp-owner",
        ]
        .iter()
        .any(|p| skill.join(p) == destination)
        {
            return Ok(true);
        }
    }
    Ok(false)
}
fn file_mode(path: &Path) -> Result<u32> {
    use std::os::unix::fs::PermissionsExt;
    fs::symlink_metadata(path)
        .map(|meta| meta.permissions().mode() & 0o777)
        .map_err(|e| e.to_string())
}

#[derive(Debug, PartialEq, Eq)]
enum ChangeState {
    Before,
    Published,
    Conflict,
}

impl Change {
    // The journal's mode always restores the previous permissions. Only the
    // two bundled launchers need owner execute permission at publication.
    fn published_mode(&self, root: &Path) -> u32 {
        if BOOTSTRAP_BINARIES
            .iter()
            .any(|name| self.destination == root.join(name))
        {
            self.mode | 0o100
        } else {
            self.mode
        }
    }

    fn state(&self, root: &Path) -> Result<ChangeState> {
        let actual = optional(&self.destination)?;
        let published = self.published_mode(root);
        // A client may have tightened access since review without changing
        // any bytes. Neither activation nor recovery may undo that change.
        let mode = if actual.is_some() {
            Some(file_mode(&self.destination)?)
        } else {
            None
        };
        Ok(
            if actual == self.before && mode.is_none_or(|m| m == self.mode) {
                ChangeState::Before
            } else if actual.as_ref() == Some(&self.after) && mode.is_none_or(|m| m == published) {
                ChangeState::Published
            } else {
                ChangeState::Conflict
            },
        )
    }
}

// Online Manager transactions use their own activation and recovery logic.
// Preserve their existing behavior, including byte-identical no-ops.
pub(super) fn add(
    root: &Path,
    base: &Path,
    changes: &mut Vec<Change>,
    destination: PathBuf,
    bytes: &[u8],
    executable: bool,
) -> Result<()> {
    let mode = if executable { 0o700 } else { 0o600 };
    stage_file(
        root,
        base,
        changes,
        destination,
        bytes,
        FileMode::Preserve(mode),
    )
}

enum FileMode {
    Preserve(u32),
    BundledLauncher,
}

fn stage_file(
    root: &Path,
    base: &Path,
    changes: &mut Vec<Change>,
    destination: PathBuf,
    bytes: &[u8],
    mode: FileMode,
) -> Result<()> {
    ancestor(&destination)?;
    if !allowed(root, &destination)?
        || changes.len() >= 32
        || changes.iter().any(|c| c.destination == destination)
    {
        return Err("invalid installation change".into());
    }
    let before = optional(&destination)?;
    let after = FileIdentity::of(bytes);
    let original_mode = if before.is_some() {
        file_mode(&destination)?
    } else {
        match mode {
            FileMode::Preserve(default) => default,
            FileMode::BundledLauncher => 0o700,
        }
    };
    let change = Change {
        destination,
        before,
        after,
        mode: original_mode,
    };
    if change.before.as_ref() == Some(&change.after)
        && (matches!(mode, FileMode::Preserve(_)) || change.published_mode(root) == original_mode)
    {
        return Ok(());
    }
    let index = changes.len();
    if let Some(id) = &change.before {
        write(
            &base.join(format!("before-{index}")),
            &read(&change.destination, id.bytes)?,
        )?;
    }
    write(&base.join(format!("after-{index}")), bytes)?;
    changes.push(change);
    Ok(())
}
fn loaded(root: &Path, journal: &str) -> Result<(Prepared, PathBuf)> {
    let plan: Prepared = super::storage::json(&root.join(journal))?;
    if plan.format != 1
        || !identifier(&plan.id)
        || plan.changes.len() > 32
        || plan.observations.len() > 2
        || plan.skills.len() > 2
        || plan.missing_sources.len() > 2
    {
        return Err("invalid installation journal".into());
    }
    let base = root.join("backups").join(&plan.id);
    guarded(&base)?;
    let mut seen = BTreeSet::new();
    for (i, c) in plan.changes.iter().enumerate() {
        if !allowed(root, &c.destination)? || !seen.insert(&c.destination) || c.mode & !0o777 != 0 {
            return Err("invalid installation journal destination".into());
        }
        ancestor(&c.destination)?;
        if optional(&base.join(format!("after-{i}")))? != Some(c.after.clone())
            || c.before.is_some() && optional(&base.join(format!("before-{i}")))? != c.before
        {
            return Err("installation backup identity differs".into());
        }
    }
    Ok((plan, base))
}
fn validate_package_paths(root: &Path, request: &Request) -> Result<()> {
    let bundled_package = instructions::bundled_manager_input(&request.package);
    let bundled_instructions = instructions::bundled_manager_input(&request.instructions);
    for (path, bundled) in [
        (&request.package, bundled_package),
        (&request.instructions, bundled_instructions),
    ] {
        if bundled {
            instructions::guarded_read(path)?;
        } else {
            ancestor(path)?;
            guarded(path)?;
        }
        if root.starts_with(path) || path.starts_with(root) {
            return Err(
                "installation overlaps package, instructions, workspace or Inkscape".into(),
            );
        }
    }
    Ok(())
}

fn validate_profile_paths(root: &Path, workspace: &Path, inkscape: &Path) -> Result<()> {
    ancestor(workspace)?;
    guarded(workspace)?;
    if root.starts_with(workspace) || workspace.starts_with(root) {
        return Err("installation overlaps package, instructions, workspace or Inkscape".into());
    }
    external_engine(inkscape)?;
    if inkscape.starts_with(root) {
        return Err("Inkscape overlaps the installation".into());
    }
    if !workspace.is_dir()
        || !inkscape.is_file()
        || inkscape.file_name().is_none_or(|n| n != "inkscape")
    {
        return Err("choose an existing SVG workspace and Inkscape executable".into());
    }
    Ok(())
}

fn validate_configured_profile(root: &Path, settings: &Settings) -> Result<PathBuf> {
    settings.validate()?;
    check_workspace_overlap(root, settings)?;
    let workspace = std::env::split_paths(std::ffi::OsStr::new(
        &settings.environment["INKSCAPE_MCP_WORKSPACE_ROOTS"],
    ))
    .next()
    .ok_or("choose an SVG workspace")?;
    let engine = saved_engine(settings).ok_or("Choose an executable Inkscape installation.")?;
    validate_profile_paths(root, &workspace, &engine)?;
    Ok(engine)
}

fn check_workspace_overlap(root: &Path, settings: &Settings) -> Result<()> {
    if std::env::split_paths(&settings.environment["INKSCAPE_MCP_WORKSPACE_ROOTS"])
        .any(|workspace| root.starts_with(&workspace) || workspace.starts_with(root))
    {
        return Err("installation overlaps the saved drawing workspace".into());
    }
    Ok(())
}

fn configure_profile(settings: &mut Settings, request: &Request) -> Result<()> {
    if request.workspace_changed {
        let saved = std::env::split_paths(std::ffi::OsStr::new(
            &settings.environment["INKSCAPE_MCP_WORKSPACE_ROOTS"],
        ));
        let roots = std::iter::once(request.workspace.clone())
            .chain(saved.skip(1).filter(|path| path != &request.workspace));
        let joined = std::env::join_paths(roots).map_err(|_| "invalid workspace path")?;
        settings.environment.insert(
            "INKSCAPE_MCP_WORKSPACE_ROOTS".into(),
            joined.into_string().map_err(|_| "invalid workspace path")?,
        );
    }
    if request.inkscape_changed {
        external_engine(&request.inkscape)?;
        if request
            .inkscape
            .file_name()
            .is_none_or(|name| name != "inkscape")
        {
            return Err("choose an executable named inkscape".into());
        }
        let parent = request
            .inkscape
            .parent()
            .ok_or("missing Inkscape directory")?;
        let saved = std::env::split_paths(std::ffi::OsStr::new(&settings.environment["PATH"]));
        let paths = std::iter::once(parent.to_path_buf()).chain(saved.filter(|dir| dir != parent));
        let joined = std::env::join_paths(paths).map_err(|_| "invalid Inkscape directory")?;
        settings.environment.insert(
            "PATH".into(),
            joined
                .into_string()
                .map_err(|_| "invalid Inkscape directory")?,
        );
    }
    settings.validate()
}

// Only compare after checking both runtime inventories and instruction bundles.
// A download names the archive, while an offline install names its FILES.json.
fn same_verified_components(root: &Path, installed: &Selector, bundled: &Pair) -> bool {
    let mut comparable = bundled.clone();
    comparable
        .runtime
        .asset
        .clone_from(&installed.current.runtime.asset);
    if comparable == installed.current {
        return true;
    }
    // A component-only update can retain an older instruction label and the
    // runtime's original release. Repair must not rewrite these origins. Keep
    // explicit version changes on healthy installs and compare all contracts.
    comparable.tag.clone_from(&installed.current.tag);
    comparable
        .runtime
        .distribution_tag
        .clone_from(&installed.current.runtime.distribution_tag);
    comparable
        .instructions
        .version
        .clone_from(&installed.current.instructions.version);
    comparable == installed.current
        && installation_report(root, installed)["bootstrap_damaged"] == true
}

fn prepare_bundled(
    root: &Path,
    request: &mut Request,
    existing: Option<Selector>,
) -> Result<Selector> {
    let bundled_package = instructions::bundled_manager_input(&request.package);
    let bundled_instructions = instructions::bundled_manager_input(&request.instructions);
    super::progress::stage("prepare", "Preparing and verifying bundled files…");
    let offline = tempfile::Builder::new()
        .prefix("offline-")
        .tempdir_in(root.join("staging"))
        .map_err(|e| e.to_string())?;
    if bundled_package || bundled_instructions {
        let snapshot = offline.path().join("Manager.app");
        let source = super::manager_app::snapshot_current(&snapshot)?;
        for (input, bundled) in [
            (&mut request.package, bundled_package),
            (&mut request.instructions, bundled_instructions),
        ] {
            if bundled {
                *input = snapshot.join(input.strip_prefix(&source).map_err(|e| e.to_string())?);
            }
        }
    }
    if request.package.is_file() {
        let staging = offline.path().canonicalize().map_err(|e| e.to_string())?;
        super::archive::extract(
            &request.package,
            &staging,
            Path::new("inkscape-mcp-macos-arm64"),
        )
        .map_err(|e| e.to_string())?;
        request.package = staging.join("inkscape-mcp-macos-arm64");
    }
    let metadata: Value = super::storage::json(
        &crate::runtime_layout::library(&request.package).join("package.json"),
    )?;
    if metadata["update_contract"]["text_interface"] != TEXT_INTERFACE
        || metadata["update_contract"]["helper_protocol"] != HELPER_PROTOCOL
    {
        return Err("package does not support the installation contract".into());
    }
    let offline_metadata = request
        .instructions
        .parent()
        .ok_or("missing bundled resource directory")?
        .join("offline-components.json");
    let (distribution, runtime_distribution) = if present(&offline_metadata) {
        let offline: Value = super::storage::json(&offline_metadata)?;
        if offline["runtime_build"] != metadata["build_info"]["build_id"] {
            return Err("offline runtime metadata differs from the verified package".into());
        }
        let distribution = offline["distribution"]
            .as_str()
            .filter(|tag| identifier(tag))
            .ok_or("invalid offline distribution identity")?;
        let runtime = offline
            .get("runtime_distribution")
            .unwrap_or(&offline["distribution"])
            .as_str()
            .filter(|tag| identifier(tag))
            .ok_or("invalid offline runtime identity")?;
        (distribution.to_owned(), runtime.to_owned())
    } else {
        ("bundled".into(), "bundled".into())
    };
    let runtime = RuntimeManifest {
        format: 1,
        distribution_tag: runtime_distribution,
        build_id: metadata["build_info"]["build_id"]
            .as_str()
            .filter(|id| identifier(id))
            .ok_or("missing build")?
            .into(),
        source_revision: metadata["build_info"]["revision"]
            .as_str()
            .ok_or("missing revision")?
            .into(),
        os: std::env::consts::OS.into(),
        architecture: std::env::consts::ARCH.into(),
        minimum_os_major: 15,
        text_interface: TEXT_INTERFACE,
        helper_protocol: HELPER_PROTOCOL,
        launcher_minimum: LAUNCHER_VERSION,
        asset: Asset {
            name: "bundled-runtime.tar.gz".into(),
            identity: FileIdentity::of(&read(
                &request.package.join("FILES.json"),
                2 * 1024 * 1024,
            )?),
        },
    };
    // stage_runtime verifies each tree against its own inventory and reuses
    // occupied build IDs. Require the same inventory before issuing receipts.
    let target = root.join("runtime").join(&runtime.build_id);
    if present(&target)
        && FileIdentity::of(&read(&target.join("FILES.json"), 2 * 1024 * 1024)?)
            != runtime.asset.identity
    {
        return Err("installed runtime inventory differs from the bundled build".into());
    }
    stage_runtime(root, &request.package, &runtime)?;
    let bundle = instructions::Instructions::load(&request.instructions)?;
    stage_instructions(root, &request.instructions, &bundle.manifest)?;
    let mut selected = Selector {
        format: 1,
        current: Pair {
            runtime,
            instructions: bundle.manifest,
            tag: distribution,
        },
        previous: existing.as_ref().map(|s| s.current.clone()),
        channel: existing
            .as_ref()
            .map(|s| s.channel.clone())
            .unwrap_or_else(|| request.channel.clone()),
    };
    if let Some(old) = existing
        && same_verified_components(root, &old, &selected.current)
    {
        selected = old;
    }
    // Authorize the retained rollback runtime for this helper before replacing it.
    if let Some(previous) = &selected.previous {
        stage_runtime(root, &runtime_path(root, previous)?, &previous.runtime)?;
    }
    Ok(selected)
}

fn verify_launcher(
    current: &Path,
    actor: &FileIdentity,
    launcher: &Path,
    installed: &FileIdentity,
) -> Result<()> {
    if actor != installed {
        // An explicit bootstrap upgrade may retain an older immutable signed runtime.
        // Ad-hoc checkpoints require byte identity; independent bootstrap code must
        // have the same verified Developer ID team as the compatible runtime.
        let actor_team =
            crate::client_management::signature_team(current).map_err(|e| e.to_string())?;
        let runtime_team =
            crate::client_management::signature_team(launcher).map_err(|e| e.to_string())?;
        if actor_team.is_none() || actor_team != runtime_team {
            return Err("installer differs from the verified launcher and has no matching Developer ID team".into());
        }
    }
    Ok(())
}

fn prepare_bootstrap(
    root: &Path,
    base: &Path,
    changes: &mut Vec<Change>,
    selected: &Selector,
) -> Result<()> {
    let current = std::env::current_exe().map_err(|e| e.to_string())?;
    // Always our bundled executable, never the discovered legacy launcher.
    let bytes = read(&current, 128 * 1024 * 1024)?;
    let runtime_launcher = crate::runtime_layout::binary(
        &crate::runtime_layout::library(&runtime_path(root, &selected.current)?),
        "inkscape-mcp-launcher",
    );
    verify_launcher(
        &current,
        &FileIdentity::of(&bytes),
        &runtime_launcher,
        &FileIdentity::of(&read(&runtime_launcher, 128 * 1024 * 1024)?),
    )?;
    stage_bootstrap(root, base, changes, &bytes)
}

fn stage_bootstrap(
    root: &Path,
    base: &Path,
    changes: &mut Vec<Change>,
    bytes: &[u8],
) -> Result<()> {
    for name in BOOTSTRAP_BINARIES {
        stage_file(
            root,
            base,
            changes,
            root.join(name),
            bytes,
            FileMode::BundledLauncher,
        )?;
    }
    add(
        root,
        base,
        changes,
        root.join("bootstrap.json"),
        &serde_json::to_vec_pretty(&bootstrap_identity(bytes)).map_err(|e| e.to_string())?,
        false,
    )?;
    Ok(())
}

fn check_retained_pair(root: &Path, selected: &Selector, settings: &Settings) -> Result<()> {
    // A newer runtime may have been installed by another signed helper. Probe
    // verifies the signer and records this helper before doctor runs.
    probe(root, &selected.current, settings)?;
    doctor(root, &selected.current, settings)
}
fn review_repair(root: &Path, selected: &Selector, settings: &Settings) -> Result<()> {
    review_runtime(root, &selected.current, settings)
}

// Repair deliberately has no path to prepare_bundled, client registration or
// skill merging. A missing executable is fixed only after an explicit choice.
fn prepare_repair(
    root: &Path,
    request: &Request,
    check: fn(&Path, &Selector, &Settings) -> Result<()>,
) -> Result<Value> {
    let baseline = repair_baseline(root)?;
    let (selected, mut settings) = verified_profile(root).map_err(|_| UNAVAILABLE)?;
    let installed = installation_report(root, &selected);
    let launcher = launcher_needs_repair(&installed);
    let receipt = if launcher {
        None
    } else {
        receipt::inspect(root, &selected.current)?
    };
    let repair_receipt = receipt.is_some();
    let missing_engine = usable_engine(root, &settings).is_none();
    if !launcher && !repair_receipt && !missing_engine {
        return Err("This installation no longer needs repair. Inspect it again.".into());
    }
    let previous = settings.environment.clone();
    configure_profile(&mut settings, request)?;
    // Older Managers can explicitly choose a replacement workspace. Check
    // the resulting folders before staging anything or asking for Inkscape.
    check_repair_workspaces(root, &settings)?;
    if missing_engine && !request.inkscape_changed {
        return Err("Choose the installed Inkscape app before reviewing repair.".into());
    }
    let inkscape = validate_configured_profile(root, &settings)?;
    if request.inkscape_changed && inkscape != request.inkscape {
        return Err("The selected Inkscape executable is unavailable.".into());
    }
    let workspace_changed = previous["INKSCAPE_MCP_WORKSPACE_ROOTS"]
        != settings.environment["INKSCAPE_MCP_WORKSPACE_ROOTS"];
    let inkscape_changed = previous["PATH"] != settings.environment["PATH"];
    let id = uuid::Uuid::new_v4().to_string();
    let base = root.join("backups").join(&id);
    mkdir(&base)?;
    let mut changes = Vec::new();
    if launcher {
        prepare_bootstrap(root, &base, &mut changes, &selected)?;
    } else {
        let current = std::env::current_exe().map_err(|e| e.to_string())?;
        let permanent = root.join("bin/inkscape-mcp-launcher");
        verify_launcher(
            &current,
            &FileIdentity::of(&read(&current, 128 * 1024 * 1024)?),
            &permanent,
            &baseline["bin/inkscape-mcp-launcher"]
                .as_ref()
                .ok_or(UNAVAILABLE)?
                .0,
        )?;
    }
    if workspace_changed || inkscape_changed {
        add(
            root,
            &base,
            &mut changes,
            root.join("settings.json"),
            &serde_json::to_vec_pretty(&settings).map_err(|e| e.to_string())?,
            false,
        )?;
    }
    let plan = Prepared {
        format: 1,
        id: id.clone(),
        changes,
        selector: selected,
        retained: None,
        repair: Some(RepairReview {
            baseline,
            launcher,
            receipt,
            inkscape,
        }),
        observations: BTreeMap::new(),
        skills: BTreeMap::new(),
        missing_sources: Vec::new(),
    };
    verify_observations(root, &plan)?;
    super::progress::stage("probe", "Checking the installed MCP connection…");
    check(root, &plan.selector, &settings)?;
    verify_observations(root, &plan)?;
    write_json(&root.join("installation-prepared.json"), &plan)?;
    Ok(json!({
        "state": "prepared", "configure_only": false, "repair_only": true,
        "repair_kind": if launcher || repair_receipt { "launcher" } else { "inkscape" },
        "repair_receipt":repair_receipt,
        "workspace_changed":workspace_changed, "inkscape_changed":inkscape_changed,
        "skipped_skills": [], "recovery_actions": [], "backup":base, "preparation_id":id,
        "changes":plan.changes.iter().map(|c| &c.destination).collect::<Vec<_>>(),
        "installed":installed
    }))
}

/// Preparation may stage immutable files but never changes client bindings or selection.
pub fn prepare(root: &Path, mut request: Request) -> Result<Value> {
    super::progress::stage(
        "prerequisites",
        "Checking prerequisites and preservation guards…",
    );
    ancestor(root)?;
    if !matches!(request.channel.as_str(), "stable" | "prerelease")
        || !request.repair_only && request.clients.is_empty()
        || request.clients.len() > 2
        || request.expected_connected.len() > request.clients.len()
        || request
            .expected_connected
            .iter()
            .any(|name| !request.clients.contains(name))
        || request
            .expected_connected
            .iter()
            .collect::<BTreeSet<_>>()
            .len()
            != request.expected_connected.len()
        || request
            .clients
            .iter()
            .any(|n| !matches!(n.as_str(), "codex" | "claude"))
        || request.clients.iter().collect::<BTreeSet<_>>().len() != request.clients.len()
    {
        return Err("choose one or both supported clients and a valid channel".into());
    }
    if request.repair_only {
        if request.configure_only
            || request.legacy_source.is_some()
            || request.expect_installed != Some(true)
            || request.workspace_changed
            || !request.clients.is_empty()
            || request.install_skills
            || !present(&root.join("active.json"))
        {
            return Err("Repair requires an existing installation without client, skill or workspace changes.".into());
        }
        let _lock = Lock::acquire(root)?;
        return prepare_repair(root, &request, review_repair);
    }
    if request.configure_only {
        if request.legacy_source.is_some() || !present(&root.join("active.json")) {
            return Err("Configure requires an existing installation without migration.".into());
        }
    } else {
        if (request.workspace_changed || request.inkscape_changed)
            && request.legacy_source.is_none()
            && request.expect_installed != Some(true)
        {
            return Err("Path changes require a saved profile.".into());
        }
        validate_profile_paths(root, &request.workspace, &request.inkscape)?;
        validate_package_paths(root, &request)?;
    }
    mkdir(root)?;
    let _lock = Lock::acquire(root)?;
    // Earlier Managers reviewed launcher repair as an offline reinstall.
    // Keep that request working without ever selecting the bundled pair.
    if !request.configure_only
        && request.legacy_source.is_none()
        && request.expect_installed == Some(true)
        && present(&root.join("active.json"))
    {
        return prepare_repair(root, &request, review_repair);
    }
    if !request.configure_only {
        recover_locked(root)?;
    }
    // A folder inspected as empty may now contain another Manager's installation.
    // Guard the wizard's intent under the same lock as selection and staging.
    let installed = present(&root.join("active.json"));
    if request
        .expect_installed
        .is_some_and(|expected| expected != installed)
    {
        return Err(
            "The installation changed since inspection. Inspect it again before continuing.".into(),
        );
    }
    let baseline = request
        .configure_only
        .then(|| retained_installation(root))
        .transpose()?;
    for name in [
        "bin",
        "runtime",
        "instructions",
        "staging",
        "backups",
        "history",
        "backups/legacy-configuration",
    ] {
        mkdir(&root.join(name))?;
    }
    let mut existing = if installed {
        Some(selector(root)?)
    } else {
        None
    };
    if existing.is_none()
        && [
            "settings.json",
            "bootstrap.json",
            "bin/inkscape-mcp",
            "bin/inkscape-mcp-launcher",
        ]
        .iter()
        .any(|p| present(&root.join(p)))
    {
        return Err("installation root contains unrecognized files; select another root or recover it first".into());
    }
    let mut settings = if let Some(source) = &request.legacy_source {
        ancestor(source)?;
        if existing.is_some() {
            let installed: Settings = super::storage::json(&root.join("settings.json"))?;
            if installed.legacy_skill_owner != *source {
                return Err("existing installation belongs to another migration source; preserve it or choose another root".into());
            }
        }
        import_settings(source)?.1
    } else if existing.is_some() {
        super::storage::json(&root.join("settings.json"))?
    } else {
        Settings {
            format: 1,
            legacy_skill_owner: root.into(),
            environment: BTreeMap::from([
                (
                    "INKSCAPE_MCP_WORKSPACE_ROOTS".into(),
                    request
                        .workspace
                        .to_str()
                        .ok_or("invalid workspace")?
                        .into(),
                ),
                (
                    "PATH".into(),
                    format!(
                        "{}:/usr/bin:/bin",
                        request.inkscape.parent().unwrap().display()
                    ),
                ),
                ("INKSCAPE_MCP_LIVE_ENABLED".into(), "true".into()),
                ("INKSCAPE_MCP_ENGINE_MODE".into(), "per_call".into()),
                ("SENTRY_TRACES_SAMPLE_RATE".into(), "0".into()),
            ]),
            skills: Vec::new(),
        }
    };
    settings.validate()?;
    // Repair and legacy migration import saved paths too. An explicit picker
    // change overrides only that field, using the same rules as Save settings.
    let editing_paths = request.workspace_changed || request.inkscape_changed;
    let previous_settings = (request.configure_only || editing_paths).then(|| settings.clone());
    if editing_paths {
        configure_profile(&mut settings, &request)?;
    }
    if !request.configure_only {
        repair_missing_engine(&mut settings, &request.inkscape)?;
    }
    let retained = if request.configure_only || editing_paths {
        let inkscape = validate_configured_profile(root, &settings)?;
        if request.inkscape_changed && inkscape != request.inkscape {
            return Err("The selected Inkscape executable is unavailable.".into());
        }
        baseline.map(|baseline| ConfigurationReview { baseline, inkscape })
    } else {
        None
    };
    let workspace_changed = previous_settings.as_ref().is_some_and(|previous| {
        previous.environment["INKSCAPE_MCP_WORKSPACE_ROOTS"]
            != settings.environment["INKSCAPE_MCP_WORKSPACE_ROOTS"]
    });
    let inkscape_changed = previous_settings
        .as_ref()
        .is_some_and(|previous| previous.environment["PATH"] != settings.environment["PATH"]);
    check_workspace_overlap(root, &settings)?;
    if let Some(old) = &mut existing {
        if !request.configure_only && transaction::recover(root, &settings)? {
            *old = selector(root)?;
        }
        validate_pair(root, &old.current)?;
    }
    let selected = if let Some(retained) = &retained {
        let selected = existing.ok_or("Configure requires an existing installation")?;
        if installation_report(root, &selected)["bootstrap_damaged"] == true
            || pending_launcher_receipt(root, &selected.current)?.is_some()
        {
            return Err("The installed launcher needs repair before configuring clients.".into());
        }
        let current = std::env::current_exe().map_err(|e| e.to_string())?;
        let actor = FileIdentity::of(&read(&current, 128 * 1024 * 1024)?);
        verify_launcher(
            &current,
            &actor,
            &root.join("bin/inkscape-mcp-launcher"),
            &retained.baseline.launcher,
        )?;
        selected
    } else {
        prepare_bundled(root, &mut request, existing)?
    };
    super::progress::stage("probe", "Checking the installed MCP connection…");
    if request.configure_only {
        check_retained_pair(root, &selected, &settings)?;
    } else {
        doctor(root, &selected.current, &settings)?;
        probe(root, &selected.current, &settings)?;
    }
    let id = uuid::Uuid::new_v4().to_string();
    let base = root.join("backups").join(&id);
    mkdir(&base)?;
    let mut changes = Vec::new();
    let mut skipped_skills = Vec::new();
    let mut observations = BTreeMap::new();
    let mut skills = BTreeMap::new();
    let mut missing_sources = Vec::new();
    let mut recovery_actions = Vec::new();
    let mut registrations = Vec::new();
    let launcher = root.join("bin/inkscape-mcp-launcher");
    if !request.configure_only {
        prepare_bootstrap(root, &base, &mut changes, &selected)?;
    }
    for crate::client_management::InstallationBinding {
        name,
        config,
        entry,
        skill,
    } in bindings()?
    {
        if !request.clients.contains(&name) {
            continue;
        }
        let entry = entry?;
        let config_before = optional(&config)?;
        let before = if let Some(id) = &config_before {
            String::from_utf8(read(&config, id.bytes)?)
                .map_err(|_| "invalid client configuration encoding")?
        } else {
            String::new()
        };
        if crate::client_management::installation_entry(&name, &before)
            .map_err(|_| "client configuration changed; review again")?
            != entry
        {
            return Err("client configuration changed; review again".into());
        }
        observations.insert(config.clone(), config_before);
        let assessment = super::ownership::assess(root, entry.as_ref(), &skill);
        let stale = assessment.status == "stale";
        let keep_registration = request.keep_registration(&name, assessment.status)?;
        // Codex app and CLI share this profile. Registration is a preserving
        // config edit, so it does not require discovering or executing either
        // client (Finder launches commonly have no CLI on PATH).
        if !keep_registration && name != "codex" && !client_available(&name) {
            return Err(format!(
                "{name} client is missing; install it before connecting"
            ));
        }
        if entry.is_some()
            && !stale
            && assessment.status != "selected"
            && !(assessment.status == "existing"
                && request.legacy_source.as_ref() == assessment.source.as_ref())
        {
            return Err(format!(
                "client binding belongs to another installation; {} Effective configuration: {}",
                assessment.explanation,
                config.display()
            ));
        }
        if stale {
            missing_sources.push(assessment.source.clone().unwrap());
            recovery_actions.push(json!({"client":name,"config":config,"skill":skill,"previous_source":assessment.source,"action":"Back up the full configuration, replace the confirmed stale registration and transfer the managed skill using its preserved baseline."}));
        }
        if !keep_registration {
            let after =
                crate::client_management::installation_registration(&name, &before, &launcher)
                    .map_err(|e| e.to_string())?;
            add(root, &base, &mut changes, config, after.as_bytes(), false)?;
            registrations.push(name);
        }
        let owned = stale || skill_owned(root, &skill, &settings)?;
        if owned || !present(&skill) {
            let skill_before = if present(&skill) {
                inventory(&skill, 16 * 1024 * 1024)?
            } else {
                BTreeMap::new()
            };
            skills.insert(skill.clone(), skill_before);
        }
        // Configuring an existing connection can add a missing skill. It does
        // not refresh existing guidance or adopt a different skill owner.
        if keep_registration && (!request.install_skills || present(&skill)) {
            if request.install_skills && !owned {
                skipped_skills.push(skill);
            }
            continue;
        }
        if present(&skill) && !owned {
            settings.skills.retain(|p| p != &skill);
            skipped_skills.push(skill);
        } else if owned {
            // Two already-connected clients may both leave the change list empty.
            // Their personal files and merge stages must still stay separate.
            let skill_index = skills.len() - 1;
            copy_tree(
                &skill,
                &base.join(format!("skill-original-{skill_index}")),
                16 * 1024 * 1024,
            )?;
            let mut merge_settings = settings.clone();
            if stale {
                merge_settings.legacy_skill_owner = assessment.source.unwrap();
            }
            transaction::prepare_skill(
                root,
                &base,
                skill_index,
                &skill,
                &selected.current,
                &merge_settings,
            )?;
            let staged = base.join(format!("new-{skill_index}"));
            for file in [
                "SKILL.md",
                "agents/openai.yaml",
                ".inkscape-mcp-upstream/SKILL.md",
                ".inkscape-mcp-upstream/agents/openai.yaml",
                ".inkscape-mcp-owner",
            ] {
                add(
                    root,
                    &base,
                    &mut changes,
                    skill.join(file),
                    &read(&staged.join(file), 256 * 1024)?,
                    false,
                )?;
            }
            if !settings.skills.contains(&skill) {
                settings.skills.push(skill);
            }
        } else if request.install_skills {
            mkdir(skill.parent().ok_or("missing skill parent")?)?;
            for file in ["SKILL.md", "agents/openai.yaml"] {
                let bytes = read(
                    &instruction_path(root, &selected.current)?
                        .join("skills/inkscape-mcp")
                        .join(file),
                    256 * 1024,
                )?;
                add(root, &base, &mut changes, skill.join(file), &bytes, false)?;
                add(
                    root,
                    &base,
                    &mut changes,
                    skill.join(".inkscape-mcp-upstream").join(file),
                    &bytes,
                    false,
                )?;
            }
            add(
                root,
                &base,
                &mut changes,
                skill.join(".inkscape-mcp-owner"),
                root.to_str().ok_or("invalid root")?.as_bytes(),
                false,
            )?;
            if !settings.skills.contains(&skill) {
                settings.skills.push(skill);
            }
        }
    }
    settings.validate()?;
    if !request.configure_only
        || previous_settings.as_ref().is_none_or(|previous| {
            previous.environment != settings.environment || previous.skills != settings.skills
        })
    {
        add(
            root,
            &base,
            &mut changes,
            root.join("settings.json"),
            &serde_json::to_vec_pretty(&settings).map_err(|e| e.to_string())?,
            false,
        )?;
    }
    if !registrations.is_empty() {
        let record = root.join("backups/legacy-configuration/clients.json");
        let mut recorded: Vec<String> = if present(&record) {
            super::storage::json(&record)?
        } else {
            Vec::new()
        };
        let count = recorded.len();
        for name in &request.clients {
            if registrations.contains(name) && !recorded.contains(name) {
                recorded.push(name.clone());
            }
        }
        if !request.configure_only || recorded.len() != count {
            add(
                root,
                &base,
                &mut changes,
                record,
                &serde_json::to_vec(&recorded).unwrap(),
                false,
            )?;
        }
    }
    if !request.configure_only && (!installed || selector(root)? != selected) {
        // Selection is the last publication boundary; client bindings may point here while
        // the journal exists, so launcher startup recovers before serving MCP.
        add(
            root,
            &base,
            &mut changes,
            root.join("active.json"),
            &serde_json::to_vec_pretty(&selected).unwrap(),
            false,
        )?;
    }
    let plan = Prepared {
        retained,
        repair: None,
        format: 1,
        id: id.clone(),
        changes,
        selector: selected,
        observations,
        skills,
        missing_sources,
    };
    verify_observations(root, &plan)?;
    write_json(&root.join("installation-prepared.json"), &plan)?;
    Ok(json!({
        "state": "prepared", "configure_only": request.configure_only,
        "workspace_changed": workspace_changed, "inkscape_changed": inkscape_changed,
        "skipped_skills": skipped_skills, "recovery_actions": recovery_actions,
        "backup": base, "preparation_id": id,
        "changes": plan.changes.iter().map(|c| &c.destination).collect::<Vec<_>>(),
        "installed": installation_report(root, &plan.selector)
    }))
}
pub(super) fn apply_file(path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    mkdir(path.parent().ok_or("missing destination parent")?)?;
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    if present(path) {
        guarded(path)?;
    }
    let mut staged =
        tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(|e| e.to_string())?;
    staged.write_all(bytes).map_err(|e| e.to_string())?;
    staged
        .as_file()
        .set_permissions(fs::Permissions::from_mode(mode))
        .map_err(|e| e.to_string())?;
    staged.as_file().sync_all().map_err(|e| e.to_string())?;
    staged.persist(path).map_err(|e| e.to_string())?;
    sync_dir(path.parent().unwrap())
}
fn recover_locked(root: &Path) -> Result<bool> {
    if !present(&root.join("installation-journal.json")) {
        return Ok(false);
    }
    let (plan, base) = loaded(root, "installation-journal.json")?;
    // Preflight all locations: do not erase changes made after an interruption.
    for c in &plan.changes {
        if c.state(root)? == ChangeState::Conflict {
            return Err("installation destination changed after interruption; preserved for manual recovery".into());
        }
    }
    for (i, c) in plan.changes.iter().enumerate().rev() {
        match c.state(root)? {
            ChangeState::Before => continue,
            ChangeState::Published => {}
            ChangeState::Conflict => {
                return Err("installation destination changed during recovery".into());
            }
        }
        if let Some(id) = &c.before {
            apply_file(
                &c.destination,
                &read(&base.join(format!("before-{i}")), id.bytes)?,
                c.mode,
            )?;
        } else {
            fs::remove_file(&c.destination).map_err(|e| e.to_string())?;
            sync_dir(c.destination.parent().unwrap())?;
        }
    }
    fs::remove_file(root.join("installation-journal.json")).map_err(|e| e.to_string())?;
    sync_dir(root)?;
    Ok(true)
}
pub fn recover(root: &Path) -> Result<Value> {
    let _lock = Lock::acquire(root)?;
    let manager_recovered = super::manager_app::recover_online(root)?;
    let mut changed = manager_recovered;
    changed |= recover_locked(root)?;
    if present(&root.join("transaction.json")) {
        let settings: Settings = super::storage::json(&root.join("settings.json"))?;
        settings.validate()?;
        changed |= transaction::recover(root, &settings)?;
    }
    Ok(json!({"state":"recovered","changed":changed,"manager_recovered":manager_recovered}))
}
/// Called under the launch/update lock before reading the active selector.
pub fn recover_before_launch(root: &Path) -> Result<bool> {
    let changed = super::manager_app::recover_online(root)?;
    Ok(recover_locked(root)? || changed)
}
// Compensating an interrupted write restores its exact preimage. An explicit
// rollback must never deliberately put back a known-broken entry point.
fn check_rollback_launchers(root: &Path, plan: &Prepared, base: &Path) -> Result<()> {
    let refused = "Rollback would undo a launcher repair. Keep this installation and select the earlier component release with --release.";
    let previous = |name: &str| {
        let path = root.join(name);
        plan.changes
            .iter()
            .enumerate()
            .find(|(_, c)| c.destination == path)
    };
    let identity = match previous("bootstrap.json") {
        Some((_, change)) if change.before.is_none() => None,
        Some((index, _)) => Some(base.join(format!("before-{index}"))),
        None => present(&root.join("bootstrap.json")).then(|| root.join("bootstrap.json")),
    };
    let mut expected = identity
        .map(|path| super::storage::json::<BootstrapIdentity>(&path))
        .transpose()
        .map_err(|_| refused)?
        .map(|saved| saved.executable);
    for name in BOOTSTRAP_BINARIES {
        let path = root.join(name);
        let (file, mode) = match previous(name) {
            Some((_, change)) => (change.before.clone(), change.mode),
            None => (optional(&path)?, file_mode(&path)?),
        };
        let file = file.ok_or(refused)?;
        if mode & 0o100 == 0 || expected.as_ref().is_some_and(|id| *id != file) {
            return Err(refused.into());
        }
        expected = Some(file);
    }
    Ok(())
}

/// Restore the last wizard upgrade only while all changed destinations still match.
/// Later client/skill edits are preserved and require manual reconciliation.
pub fn rollback_if_selected(root: &Path) -> Result<Option<Value>> {
    if !present(&root.join("installation-last.json")) {
        return Ok(None);
    }
    let (plan, base) = loaded(root, "installation-last.json")?;
    // Older repairs may have recorded a plan containing only permissions or
    // preferences. Applying it would undo the repair and keep the same pair.
    if !plan.changes_selection(root)
        || selector(root)? != plan.selector
        || plan.selector.previous.is_none()
    {
        return Ok(None);
    }
    let mut later_settings = false;
    for change in &plan.changes {
        if change.state(root)? != ChangeState::Published {
            if change.destination == root.join("settings.json") {
                later_settings = true;
                continue;
            }
            return Err(
                "installation changed since wizard upgrade; rollback preserves later edits".into(),
            );
        }
    }
    if later_settings {
        return saved_settings::rollback(root, plan.selector).map(Some);
    }
    check_rollback_launchers(root, &plan, &base)?;
    super::progress::stage(
        "activate",
        "Updating client configuration, skills and installation settings…",
    );
    write_json(&root.join("installation-journal.json"), &plan)?;
    recover_locked(root)?;
    let mut result = installation_report(root, &selector(root)?);
    result["changed"] = json!(true);
    result["client_reconnect_required"] = json!(true);
    result["skill_reload_required"] = json!(true);
    Ok(Some(result))
}
fn write_activation_journal(root: &Path, plan: &Prepared) -> Result<()> {
    let path = root.join("installation-journal.json");
    if plan.retained.is_none() && plan.repair.is_none() {
        return write_json(&path, plan);
    }
    // A settings change or interrupted repair can leave the previous launcher. Older launchers
    // reject extra fields, including the newer review-only observations.
    #[derive(Serialize)]
    struct Recovery<'a> {
        format: u32,
        id: &'a str,
        changes: &'a [Change],
        selector: &'a Selector,
    }
    write_json(
        &path,
        &Recovery {
            format: plan.format,
            id: &plan.id,
            changes: &plan.changes,
            selector: &plan.selector,
        },
    )
}

fn skill_files_changed(plan: &Prepared) -> bool {
    plan.changes.iter().any(|change| {
        plan.skills
            .keys()
            .any(|skill| change.destination.starts_with(skill))
    })
}
pub fn activate(root: &Path, id: &str) -> Result<Value> {
    activate_with(root, id, review_repair)
}

fn activate_with(
    root: &Path,
    id: &str,
    check_repair: fn(&Path, &Selector, &Settings) -> Result<()>,
) -> Result<Value> {
    let _lock = Lock::acquire(root)?;
    recover_locked(root)?;
    let (plan, base) = loaded(root, "installation-prepared.json")?;
    if plan.id != id {
        return Err("prepared installation identity differs; prepare again".into());
    }
    verify_observations(root, &plan)?;
    for c in &plan.changes {
        if c.state(root)? != ChangeState::Before {
            return Err("installation changed after preparation; prepare again".into());
        }
    }
    let settings: Settings = if let Some((i, c)) = plan
        .changes
        .iter()
        .enumerate()
        .find(|(_, c)| c.destination == root.join("settings.json"))
    {
        serde_json::from_slice(&read(&base.join(format!("after-{i}")), c.after.bytes)?)
            .map_err(|e| e.to_string())?
    } else {
        super::storage::json(&root.join("settings.json"))?
    };
    let reviewed_engine = plan
        .retained
        .as_ref()
        .map(|r| &r.inkscape)
        .or_else(|| plan.repair.as_ref().map(|r| &r.inkscape));
    if let Some(engine) = reviewed_engine
        && &validate_configured_profile(root, &settings)? != engine
    {
        return Err("Inkscape changed after review; prepare again".into());
    }
    super::progress::stage("probe", "Rechecking the prepared MCP connection…");
    if plan.repair.is_some() {
        check_repair_workspaces(root, &settings)?;
        validate_pair(root, &plan.selector.current).map_err(|_| UNAVAILABLE)?;
        check_repair(root, &plan.selector, &settings)?;
    } else {
        doctor(root, &plan.selector.current, &settings)?;
        probe(root, &plan.selector.current, &settings)?;
    }
    verify_observations(root, &plan)?;
    if !plan.changes_selection(root) && selector(root)? != plan.selector {
        return Err("installation changed after preparation; prepare again".into());
    }
    let mut repaired_receipt = false;
    if let Some(repair) = &plan.repair {
        if repair.launcher {
            // The replacement is our current bundled helper. Only authorize
            // its access to the retained runtimes after explicit approval.
            if let Some(previous) = &plan.selector.previous {
                authorize_candidate(root, previous)?;
            }
            authorize_candidate(root, &plan.selector.current)?;
        } else if let Some(receipt) = &repair.receipt {
            receipt.publish(root, &plan.selector.current)?;
            repaired_receipt = true;
        }
    }
    if plan.changes.is_empty() {
        super::client_profiles::remember(root, plan.observations.keys())?;
        let mut result = installation_report(root, &plan.selector);
        result["changed"] = json!(repaired_receipt);
        result["state"] = json!("completed");
        result["client_reconnect_required"] = json!(repaired_receipt);
        result["skill_reload_required"] = json!(false);
        return Ok(result);
    }
    let keeping_components = plan.retained.is_some() || plan.repair.is_some();
    write_activation_journal(root, &plan)?;
    let result = (|| {
        for (i, c) in plan.changes.iter().enumerate() {
            if c.state(root)? != ChangeState::Before {
                return Err(
                    "installation destination changed during activation; recovery required".into(),
                );
            }
            apply_file(
                &c.destination,
                &read(&base.join(format!("after-{i}")), c.after.bytes)?,
                c.published_mode(root),
            )?;
        }
        super::client_profiles::remember(root, plan.observations.keys())?;
        if plan.changes_selection(root) {
            write_json(&root.join("installation-last.json"), &plan)?;
        } else if keeping_components && plan.selector.previous.is_some() {
            saved_settings::record(root, &plan)?;
        }
        fs::remove_file(root.join("installation-journal.json")).map_err(|e| e.to_string())?;
        sync_dir(root)?;
        super::progress::stage(
            "complete",
            "Installation completed. Restart connected clients to load it.",
        );
        let mut result = installation_report(root, &plan.selector);
        result["changed"] = json!(!plan.changes.is_empty());
        result["state"] = json!("completed");
        result["client_reconnect_required"] = json!(true);
        result["skill_reload_required"] = json!(!keeping_components || skill_files_changed(&plan));
        Ok(result)
    })();
    if result.is_err() {
        recover_locked(root)?;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::instructions::Instructions;
    #[test]
    fn changing_profile_permissions_invalidates_both_activation_and_recovery() {
        use std::os::unix::fs::PermissionsExt;
        let (_temp, root, _, _) = journal();
        let path = root.join("settings.json");
        let mut changes = Vec::new();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        add(
            &root,
            &root.join("backups/checkpoint"),
            &mut changes,
            path.clone(),
            b"reviewed",
            false,
        )
        .unwrap();
        let change = &changes[0];
        assert_eq!(change.state(&root).unwrap(), ChangeState::Before);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(change.state(&root).unwrap(), ChangeState::Conflict);
        apply_file(&path, b"reviewed", 0o644).unwrap();
        assert_eq!(change.state(&root).unwrap(), ChangeState::Published);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(change.state(&root).unwrap(), ChangeState::Conflict);
    }
    #[test]
    fn review_observations_detect_unchanged_files_extra_skill_edits_and_returned_source() {
        let (_temp, root, mut plan, _) = journal();
        let config = root.join("config-fixture");
        write(&config, b"private fixture").unwrap();
        plan.observations
            .insert(config.clone(), optional(&config).unwrap());
        let skill = root.join("skill-fixture");
        mkdir(&skill).unwrap();
        write(&skill.join("extra"), b"user").unwrap();
        plan.skills
            .insert(skill.clone(), inventory(&skill, 16 * 1024 * 1024).unwrap());
        let source = root.join("removed-source");
        plan.missing_sources.push(source.clone());
        verify_observations(&root, &plan).unwrap();
        write(&config, b"later private fixture").unwrap();
        assert!(verify_observations(&root, &plan).is_err());
        write(&config, b"private fixture").unwrap();
        write(&skill.join("extra"), b"later user").unwrap();
        assert!(verify_observations(&root, &plan).is_err());
        write(&skill.join("extra"), b"user").unwrap();
        mkdir(&source).unwrap();
        assert!(verify_observations(&root, &plan).is_err());
    }
    #[test]
    fn recovery_checks_only_the_target_clients_configuration() {
        let make = || {
            vec![
                crate::client_management::InstallationBinding {
                    name: "claude".into(),
                    config: "/home/.claude.json".into(),
                    entry: Err("unsafe configuration".into()),
                    skill: "/home/skill".into(),
                },
                crate::client_management::InstallationBinding {
                    name: "codex".into(),
                    config: "/home/.codex/config.toml".into(),
                    entry: Ok(None),
                    skill: "/home/codex-skill".into(),
                },
            ]
        };
        assert!(binding_allowed(Path::new("/home/.codex/config.toml"), make()).unwrap());
        assert!(binding_allowed(Path::new("/home/.claude.json"), make()).is_err());
        assert!(binding_allowed(Path::new("/home/skill/SKILL.md"), make()).unwrap());
    }
    #[test]
    fn skill_ownership_preserves_unmanaged_and_foreign_skills() {
        let (_temp, root, plan, _) = journal();
        let skill = root.join("custom-skill");
        mkdir(&skill).unwrap();
        write(&skill.join("SKILL.md"), b"user content").unwrap();
        let mut settings = Settings {
            format: 1,
            legacy_skill_owner: root.join("legacy"),
            environment: BTreeMap::new(),
            skills: vec![root.join("other-client/skills/inkscape-mcp")],
        };
        assert!(!skill_owned(&root, &skill, &settings).unwrap());
        let marker = skill.join(".inkscape-mcp-owner");
        write(&marker, root.to_str().unwrap().as_bytes()).unwrap();
        assert!(!skill_owned(&root, &skill, &settings).unwrap());
        settings.skills.push(skill.clone());
        for (owner, expected) in [
            (root.join("foreign"), false),
            (root.clone(), true),
            (settings.legacy_skill_owner.clone(), true),
        ] {
            write(&marker, owner.to_str().unwrap().as_bytes()).unwrap();
            assert_eq!(skill_owned(&root, &skill, &settings).unwrap(), expected);
        }
        fs::remove_file(&marker).unwrap();
        std::os::unix::fs::symlink("missing", &marker).unwrap();
        assert!(skill_owned(&root, &skill, &settings).is_err());
        assert_eq!(read(&skill.join("SKILL.md"), 128).unwrap(), b"user content");
        assert!(!plan.changes.is_empty());
    }
    #[test]
    fn custom_engine_discovery_and_missing_engine_repair_preserve_other_settings() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let old = base.join("custom engine");
        let new = base.join("moved engine");
        for directory in [&old, &new] {
            mkdir(directory).unwrap();
            fs::write(directory.join("inkscape"), b"presence only; never execute").unwrap();
            fs::set_permissions(
                directory.join("inkscape"),
                fs::Permissions::from_mode(0o700),
            )
            .unwrap();
        }
        let mut settings = Settings {
            format: 1,
            legacy_skill_owner: base.clone(),
            environment: BTreeMap::from([
                ("PATH".into(), old.to_str().unwrap().into()),
                (
                    "INKSCAPE_MCP_WORKSPACE_ROOTS".into(),
                    base.to_str().unwrap().into(),
                ),
                ("INKSCAPE_MCP_LIVE_ENABLED".into(), "false".into()),
                ("INKSCAPE_MCP_ENGINE_MODE".into(), "shell".into()),
                (
                    "SENTRY_DSN".into(),
                    "https://fixture@sentry.invalid/1".into(),
                ),
            ]),
            skills: Vec::new(),
        };
        let before = serde_json::to_value(&settings).unwrap();
        assert_eq!(saved_engine(&settings), Some(old.join("inkscape")));
        repair_missing_engine(&mut settings, &new.join("inkscape")).unwrap();
        assert_eq!(serde_json::to_value(&settings).unwrap(), before);
        fs::remove_file(old.join("inkscape")).unwrap();
        assert!(saved_engine(&settings).is_none());
        repair_missing_engine(&mut settings, &new.join("inkscape")).unwrap();
        assert_eq!(saved_engine(&settings), Some(new.join("inkscape")));
        assert_eq!(
            std::env::split_paths(std::ffi::OsStr::new(&settings.environment["PATH"]))
                .collect::<Vec<_>>(),
            vec![new.clone(), old]
        );
        let mut repaired = serde_json::to_value(&settings).unwrap();
        repaired["environment"]["PATH"] = before["environment"]["PATH"].clone();
        assert_eq!(repaired, before);
        fs::set_permissions(new.join("inkscape"), fs::Permissions::from_mode(0o600)).unwrap();
        assert!(saved_engine(&settings).is_none());
        assert!(
            external_engine(&new.join("inkscape"))
                .unwrap_err()
                .contains("executable")
        );
        let missing = serde_json::to_value(&settings).unwrap();
        assert!(
            repair_missing_engine(&mut settings, &base.join("bad:directory/inkscape")).is_err()
        );
        assert_eq!(serde_json::to_value(&settings).unwrap(), missing);
    }
    pub(super) fn journal() -> (tempfile::TempDir, PathBuf, Prepared, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap().join("install");
        mkdir(&root.join("backups/checkpoint")).unwrap();
        let base = root.join("backups/checkpoint");
        let mut changes = Vec::new();
        write(&root.join("settings.json"), b"old settings").unwrap();
        add(
            &root,
            &base,
            &mut changes,
            root.join("settings.json"),
            b"new settings",
            false,
        )
        .unwrap();
        add(
            &root,
            &base,
            &mut changes,
            root.join("active.json"),
            b"new selector",
            false,
        )
        .unwrap();
        let runtime = RuntimeManifest {
            format: 1,
            distribution_tag: "test".into(),
            build_id: "test".into(),
            source_revision: "unknown".into(),
            os: "macos".into(),
            architecture: "aarch64".into(),
            minimum_os_major: 15,
            text_interface: 1,
            helper_protocol: 5,
            launcher_minimum: 1,
            asset: Asset {
                name: "runtime.tar.gz".into(),
                identity: FileIdentity::of(b"test"),
            },
        };
        let selector = Selector {
            format: 1,
            current: Pair {
                runtime,
                instructions: instructions::manifest("test", &instructions::default_files()),
                tag: "test".into(),
            },
            previous: None,
            channel: "stable".into(),
        };
        let plan = Prepared {
            format: 1,
            id: "checkpoint".into(),
            changes,
            selector,
            retained: None,
            repair: None,
            observations: BTreeMap::new(),
            skills: BTreeMap::new(),
            missing_sources: Vec::new(),
        };
        write_json(&root.join("installation-journal.json"), &plan).unwrap();
        (temp, root, plan, base)
    }
    #[test]
    fn identical_instruction_text_with_new_label_preserves_both_bundles() {
        let (_temp, root, plan, _base) = journal();
        mkdir(&root.join("instructions")).unwrap();
        mkdir(&root.join("staging")).unwrap();
        let source = root.join("source-text");
        mkdir(&source).unwrap();
        let files = instructions::default_files();
        for (name, bytes) in &files {
            let path = source.join(name);
            mkdir(path.parent().unwrap()).unwrap();
            write(&path, bytes).unwrap();
        }
        let first = instructions::manifest("first", &files);
        let second = instructions::manifest("second", &files);
        write_json(&source.join("manifest.json"), &first).unwrap();
        stage_instructions(&root, &source, &first).unwrap();
        let mut pair = plan.selector.current;
        pair.instructions = first.clone();
        let first_path = instruction_path(&root, &pair).unwrap();
        write_json(&source.join("manifest.json"), &second).unwrap();
        stage_instructions(&root, &source, &second).unwrap();
        pair.instructions = second.clone();
        let second_path = instruction_path(&root, &pair).unwrap();
        assert_ne!(first_path, second_path);
        assert_eq!(Instructions::load(&first_path).unwrap().manifest, first);
        assert_eq!(Instructions::load(&second_path).unwrap().manifest, second);
    }

    fn repair_fixture() -> (tempfile::TempDir, PathBuf, Request) {
        let (temp, root, mut plan, _) = journal();
        let home = root.parent().unwrap();
        fs::remove_file(root.join("installation-journal.json")).unwrap();
        let runtime = root.join("runtime/test");
        mkdir(&runtime.join("bin")).unwrap();
        mkdir(&runtime.join("libexec/inkscape-mcp")).unwrap();
        for name in [
            "inkscape-mcp",
            "inkscape-mcp-client",
            "inkscape-mcp-supervisor",
            "inkscape-mcp-inx",
            "inkscape-mcp-live",
        ] {
            write(
                &runtime.join("bin").join(name),
                b"synthetic, never executed",
            )
            .unwrap();
        }
        write_json(
            &runtime.join("libexec/inkscape-mcp/package.json"),
            &json!({"build_info":{"build_id":"test","revision":"unknown"}}),
        )
        .unwrap();
        write_json(
            &runtime.join("FILES.json"),
            &inventory(&runtime, 1024 * 1024).unwrap(),
        )
        .unwrap();
        plan.selector.previous = Some(plan.selector.current.clone());
        plan.selector.current.tag = "v9.0.0".into();
        plan.selector.current.runtime.distribution_tag = "v8.0.0".into();
        let text = instruction_path(&root, &plan.selector.current).unwrap();
        for (name, bytes) in instructions::default_files() {
            let path = text.join(name);
            mkdir(path.parent().unwrap()).unwrap();
            write(&path, &bytes).unwrap();
        }
        write_json(
            &text.join("manifest.json"),
            &plan.selector.current.instructions,
        )
        .unwrap();
        write_json(&root.join("active.json"), &plan.selector).unwrap();
        write(&root.join("installation-last.json"), b"retained rollback").unwrap();
        let workspace = home.join("drawings");
        let engine = home.join("app/inkscape");
        mkdir(&workspace).unwrap();
        apply_file(&engine, b"synthetic, never executed", 0o700).unwrap();
        write_json(&root.join("settings.json"), &json!({
            "format":1,"legacy_skill_owner":root,"skills":[],
            "environment":{"PATH":home.join("app"),"INKSCAPE_MCP_WORKSPACE_ROOTS":workspace,
                "INKSCAPE_MCP_LIVE_ENABLED":"true","INKSCAPE_MCP_ENGINE_MODE":"shell","SENTRY_ENVIRONMENT":"kept"}
        })).unwrap();
        let request: Request = serde_json::from_value(json!({
            "package":home.join("older-bundle-do-not-open"),
            "instructions":home.join("older-instructions-do-not-open"),
            "workspace":workspace,"inkscape":engine,"clients":[],"channel":"prerelease",
            "repair_only":true,"expect_installed":true
        }))
        .unwrap();
        (temp, root, request)
    }

    // Test doubles stand in only for STDIO and doctor. Inventory, preparation,
    // signature/identity checks, review and journal publication use the real paths.
    fn synthetic_check(_root: &Path, selected: &Selector, settings: &Settings) -> Result<()> {
        assert_eq!(selected.current.tag, "v9.0.0");
        assert_eq!(selected.current.runtime.distribution_tag, "v8.0.0");
        assert_eq!(settings.environment["SENTRY_ENVIRONMENT"], "kept");
        Ok(())
    }

    fn stage_test_runtime_launcher(root: &Path) {
        let runtime = root.join("runtime/test");
        fs::copy(
            std::env::current_exe().unwrap(),
            runtime.join("bin/inkscape-mcp-launcher"),
        )
        .unwrap();
        fs::remove_file(runtime.join("FILES.json")).unwrap();
        write_json(
            &runtime.join("FILES.json"),
            &inventory(&runtime, 128 * 1024 * 1024).unwrap(),
        )
        .unwrap();
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn missing_or_stale_receipt_needs_explicit_review_and_preserves_the_launcher() {
        let (_temp, root, request) = repair_fixture();
        let runtime = root.join("runtime/test");
        let contents = runtime
            .join(crate::runtime_layout::RUNTIME_APP)
            .join("Contents");
        mkdir(&contents).unwrap();
        fs::rename(runtime.join("bin"), contents.join("MacOS")).unwrap();
        fs::rename(
            runtime.join("libexec/inkscape-mcp"),
            contents.join("Resources"),
        )
        .unwrap();
        write_json(
            &contents.join("Resources/package.json"),
            &json!({"layout":"macos-runtime-app-v2","build_info":{"build_id":"test","revision":"unknown"}}),
        ).unwrap();
        fs::remove_file(runtime.join("FILES.json")).unwrap();
        write_json(
            &runtime.join("FILES.json"),
            &inventory(&runtime, 1024 * 1024).unwrap(),
        )
        .unwrap();
        let mut selected = selector(&root).unwrap();
        selected.current.runtime.launcher_minimum = 2;
        write_json(&root.join("active.json"), &selected).unwrap();
        let launcher = fs::read(std::env::current_exe().unwrap()).unwrap();
        for name in BOOTSTRAP_BINARIES {
            apply_file(&root.join(name), &launcher, 0o700).unwrap();
        }
        write_json(&root.join("bootstrap.json"), &bootstrap_identity(&launcher)).unwrap();
        let before = repair_baseline(&root).unwrap();
        let (path, expected) = pending_launcher_receipt(&root, &selected.current)
            .unwrap()
            .unwrap();
        let mut status = json!({});
        inspect_profile(&root, &mut status);
        assert_eq!(status["repair_receipt"], true);
        assert_eq!(status["repair_kind"], "launcher");
        let review = prepare_repair(&root, &request, synthetic_check).unwrap();
        assert_eq!(review["repair_receipt"], true);
        assert_eq!(review["changes"], json!([]));
        assert!(!path.exists());
        let id = review["preparation_id"].as_str().unwrap();
        assert!(activate_with(&root, id, |_, _, _| Err("probe failed".into())).is_err());
        assert!(!path.exists());
        mkdir(path.parent().unwrap()).unwrap();
        write(&path, b"stale identity").unwrap();
        assert!(activate_with(&root, id, synthetic_check).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"stale identity");
        let review = prepare_repair(&root, &request, synthetic_check).unwrap();
        let id = review["preparation_id"].as_str().unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"stale identity");
        let changed = root.join(BOOTSTRAP_BINARIES[1]);
        apply_file(&changed, b"changed after review", 0o700).unwrap();
        assert!(activate_with(&root, id, synthetic_check).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"stale identity");
        apply_file(&changed, &launcher, 0o700).unwrap();
        let restored = activate_with(&root, id, synthetic_check).unwrap();
        assert_eq!(restored["changed"], true);
        assert_eq!(restored["client_reconnect_required"], true);
        assert_eq!(fs::read(&path).unwrap(), expected);
        assert_eq!(repair_baseline(&root).unwrap(), before);
        assert!(prepare_repair(&root, &request, synthetic_check).is_err());
        assert!(activate_with(&root, id, synthetic_check).is_err());
        assert_eq!(fs::read(&path).unwrap(), expected);
    }

    #[test]
    fn launcher_repair_never_selects_an_older_bundle_or_replaces_rollback() {
        let (_temp, root, request) = repair_fixture();
        stage_test_runtime_launcher(&root);
        let unchanged = || {
            ["active.json", "installation-last.json", "settings.json"]
                .map(|name| fs::read(root.join(name)).unwrap())
        };
        let original = unchanged();
        let mut inspected = json!({});
        inspect_profile(&root, &mut inspected);
        assert_eq!(inspected["repair_kind"], "launcher");
        let review = prepare_repair(&root, &request, synthetic_check).unwrap();
        assert_eq!(review["installed"]["distribution"], "v9.0.0");
        assert_eq!(review["repair_only"], true);
        assert_eq!(
            review["changes"],
            json!([
                root.join("bin/inkscape-mcp-launcher"),
                root.join("bin/inkscape-mcp"),
                root.join("bootstrap.json")
            ])
        );
        assert_eq!(unchanged(), original);
        let id = review["preparation_id"].as_str().unwrap();
        assert!(activate_with(&root, id, |_, _, _| Err("probe failed".into())).is_err());
        assert!(!root.join("bootstrap.json").exists());
        write(&root.join("bootstrap.json"), b"intervening change").unwrap();
        assert!(activate_with(&root, id, synthetic_check).is_err());
        fs::remove_file(root.join("bootstrap.json")).unwrap();
        let result = activate_with(&root, id, synthetic_check).unwrap();
        assert_eq!(result["changed"], true);
        assert_eq!(result["skill_reload_required"], false);
        assert_eq!(unchanged(), original);
        assert!(bootstrap_executable(&root));
        assert_eq!(result["launcher_build"], env!("INKSCAPE_MCP_BUILD_ID"));
    }

    #[test]
    fn missing_engine_repair_requires_a_picker_and_changes_only_the_saved_path() {
        let (_temp, root, mut request) = repair_fixture();
        let bytes = fs::read(std::env::current_exe().unwrap()).unwrap();
        for name in BOOTSTRAP_BINARIES {
            apply_file(&root.join(name), &bytes, 0o700).unwrap();
        }
        write_json(&root.join("bootstrap.json"), &bootstrap_identity(&bytes)).unwrap();
        let new_engine = root.parent().unwrap().join("new/inkscape");
        mkdir(new_engine.parent().unwrap()).unwrap();
        fs::rename(&request.inkscape, &new_engine).unwrap();
        request.inkscape = new_engine.clone();
        let mut inspected = json!({});
        inspect_profile(&root, &mut inspected);
        assert_eq!(inspected["repair_kind"], "inkscape");
        assert_eq!(inspected["saved_inkscape_missing"], true);
        assert!(
            prepare(
                &root,
                serde_json::from_value(json!({
                    "package":request.package, "instructions":request.instructions,
                    "workspace":request.workspace,"inkscape":new_engine,"clients":[],
                    "channel":"stable","repair_only":true,"expect_installed":true
                }))
                .unwrap()
            )
            .unwrap_err()
            .contains("Choose")
        );
        let mut expected: Value = super::super::storage::json(&root.join("settings.json")).unwrap();
        request.inkscape_changed = true;
        let review = prepare_repair(&root, &request, synthetic_check).unwrap();
        assert_eq!(review["changes"], json!([root.join("settings.json")]));
        assert_eq!(review["inkscape_changed"], true);
        let id = review["preparation_id"].as_str().unwrap();
        let saved = fs::read(root.join("settings.json")).unwrap();
        fs::remove_file(&new_engine).unwrap();
        assert!(activate_with(&root, id, synthetic_check).is_err());
        assert_eq!(fs::read(root.join("settings.json")).unwrap(), saved);
        apply_file(&new_engine, b"synthetic, never executed", 0o700).unwrap();
        activate_with(&root, id, synthetic_check).unwrap();
        expected["environment"]["PATH"] = json!(format!(
            "{}:{}",
            new_engine.parent().unwrap().display(),
            root.parent().unwrap().join("app").display()
        ));
        assert_eq!(
            super::super::storage::json::<Value>(&root.join("settings.json")).unwrap(),
            expected
        );
    }

    #[test]
    fn repair_reports_an_unavailable_saved_folder_before_staging_or_choosing_inkscape() {
        let (_temp, root, request) = repair_fixture();
        let settings_path = root.join("settings.json");
        let mut settings: Settings = super::super::storage::json(&settings_path).unwrap();
        let extra = root.parent().unwrap().join("more drawings");
        settings.environment.insert(
            "INKSCAPE_MCP_WORKSPACE_ROOTS".into(),
            format!("{}:{}", request.workspace.display(), extra.display()),
        );
        write_json(&settings_path, &settings).unwrap();
        fs::remove_file(&request.inkscape).unwrap();
        for missing in [&extra, &request.workspace] {
            if missing == &request.workspace {
                mkdir(&extra).unwrap();
                fs::remove_dir(missing).unwrap();
            }
            let before = inventory(&root, 4 * 1024 * 1024).unwrap();
            let mut inspected = json!({});
            inspect_profile(&root, &mut inspected);
            assert_eq!(inspected["state"], "damaged");
            assert_eq!(inspected["repair_kind"], "unavailable");
            assert_eq!(inspected["profile_present"], true);
            assert_eq!(inspected["saved_inkscape_missing"], true);
            let message = inspected["diagnostic"].as_str().unwrap();
            assert!(message.contains(missing.to_str().unwrap()));
            assert_eq!(
                prepare_repair(&root, &request, synthetic_check).unwrap_err(),
                message
            );
            assert_eq!(inventory(&root, 4 * 1024 * 1024).unwrap(), before);
        }
        mkdir(&request.workspace).unwrap();
        let mut inspected = json!({});
        inspect_profile(&root, &mut inspected);
        assert_eq!(inspected["repair_kind"], "launcher");
        assert!(inspected.get("diagnostic").is_none());
    }

    #[test]
    fn repair_only_refuses_workspace_changes_before_preparing_files() {
        let (_temp, root, mut request) = repair_fixture();
        request.workspace_changed = true;
        request.workspace = root.parent().unwrap().join("another workspace");
        mkdir(&request.workspace).unwrap();
        let before = inventory(&root, 4 * 1024 * 1024).unwrap();
        let error = prepare(&root, request).unwrap_err();
        assert!(error.contains("workspace changes"), "{error}");
        assert_eq!(inventory(&root, 4 * 1024 * 1024).unwrap(), before);
    }

    #[test]
    fn legacy_repair_can_explicitly_replace_a_moved_workspace() {
        let (_temp, root, mut request) = repair_fixture();
        stage_test_runtime_launcher(&root);
        let moved = root.parent().unwrap().join("moved drawings");
        fs::rename(&request.workspace, &moved).unwrap();
        request.repair_only = false;
        request.clients.push("codex".into());
        request.workspace_changed = true;
        request.workspace = moved.clone();
        let original = fs::read(root.join("settings.json")).unwrap();
        let review = prepare_repair(&root, &request, synthetic_check).unwrap();
        assert_eq!(review["workspace_changed"], true);
        assert_eq!(fs::read(root.join("settings.json")).unwrap(), original);
        let id = review["preparation_id"].as_str().unwrap();
        fs::remove_dir(&moved).unwrap();
        assert!(activate_with(&root, id, synthetic_check).is_err());
        assert_eq!(fs::read(root.join("settings.json")).unwrap(), original);
        mkdir(&moved).unwrap();
        activate_with(&root, id, synthetic_check).unwrap();
        let mut inspected = json!({});
        inspect_profile(&root, &mut inspected);
        assert_eq!(inspected["workspace"], json!(moved));
        assert!(inspected["repair_kind"].is_null());
    }

    #[test]
    fn repair_refuses_damaged_selection_and_preserves_profile_presence() {
        for name in [
            "active.json",
            "settings.json",
            "runtime/test/bin/inkscape-mcp",
            "instructions",
        ] {
            let (_temp, root, request) = repair_fixture();
            let path = if name == "instructions" {
                instruction_path(&root, &selector(&root).unwrap().current)
                    .unwrap()
                    .join("initialize.txt")
            } else {
                root.join(name)
            };
            write(&path, b"damaged").unwrap();
            drop(Lock::acquire(&root).unwrap());
            let before = inventory(&root, 4 * 1024 * 1024).unwrap();
            let mut result = json!({});
            inspect_profile(&root, &mut result);
            assert_eq!(result["profile_present"], true);
            assert_eq!(result["repair_kind"], "unavailable");
            assert!(result.get("installed").is_none());
            assert_eq!(prepare(&root, request).unwrap_err(), UNAVAILABLE);
            assert_eq!(inventory(&root, 4 * 1024 * 1024).unwrap(), before);
        }
    }
    #[test]
    fn bundled_repair_keeps_downloaded_selector_and_checks_runtime_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let root = base.join("installed");
        for dir in ["runtime", "instructions", "staging"] {
            mkdir(&root.join(dir)).unwrap();
        }
        let package = base.join("package");
        mkdir(&package.join("bin")).unwrap();
        mkdir(&package.join("libexec/inkscape-mcp")).unwrap();
        for name in [
            "inkscape-mcp",
            "inkscape-mcp-client",
            "inkscape-mcp-supervisor",
            "inkscape-mcp-inx",
            "inkscape-mcp-live",
        ] {
            write(&package.join("bin").join(name), b"fixture, never executed").unwrap();
        }
        let bundle = base.join("instructions");
        let files = instructions::default_files();
        for (name, bytes) in &files {
            let path = bundle.join(name);
            mkdir(path.parent().unwrap()).unwrap();
            write(&path, bytes).unwrap();
        }
        write_json(
            &bundle.join("manifest.json"),
            &instructions::manifest("first", &files),
        )
        .unwrap();
        let mut request: Request = serde_json::from_value(json!({
            "package": package, "instructions": bundle, "channel": "prerelease",
            "workspace": base, "inkscape": base.join("inkscape"), "clients": ["codex"]
        }))
        .unwrap();
        let publish = |build: &str| {
            write_json(&package.join("libexec/inkscape-mcp/package.json"), &json!({
                "build_info":{"build_id":build, "revision":"unknown"},
                "update_contract":{"text_interface":TEXT_INTERFACE,"helper_protocol":HELPER_PROTOCOL}
            })).unwrap();
            let mut contents = inventory(&package, 1024 * 1024).unwrap();
            contents.remove("FILES.json");
            write_json(&package.join("FILES.json"), &contents).unwrap();
            write_json(
                &base.join("offline-components.json"),
                &json!({
                    "runtime_build":build, "distribution":build
                }),
            )
            .unwrap();
        };
        publish("v1.0.0");
        let first = prepare_bundled(&root, &mut request, None).unwrap();
        publish("v2.0.0");
        let mut online = prepare_bundled(&root, &mut request, Some(first.clone())).unwrap();
        assert_eq!(online.previous.as_ref(), Some(&first.current));
        online.current.runtime.asset = Asset {
            name: "inkscape-mcp-macos-arm64.tar.gz".into(),
            identity: FileIdentity::of(b"downloaded archive"),
        };
        for name in BOOTSTRAP_BINARIES {
            apply_file(&root.join(name), b"fixture, never executed", 0o700).unwrap();
        }
        let entry = root.join(BOOTSTRAP_BINARIES[0]);
        apply_file(&entry, b"fixture, never executed", 0o600).unwrap();
        assert_eq!(
            prepare_bundled(&root, &mut request, Some(online.clone())).unwrap(),
            online
        );

        // A runtime-only update retained A's text. A later distribution can
        // reuse B's runtime and re-label that same text with a new source SHA.
        write_json(
            &bundle.join("manifest.json"),
            &instructions::manifest("second", &files),
        )
        .unwrap();
        write_json(
            &base.join("offline-components.json"),
            &json!({
                "runtime_build":"v2.0.0", "runtime_distribution":"v2.0.0", "distribution":"v3.0.0"
            }),
        )
        .unwrap();
        assert_eq!(
            prepare_bundled(&root, &mut request, Some(online.clone())).unwrap(),
            online
        );
        let mut revised = files;
        revised
            .get_mut("initialize.txt")
            .unwrap()
            .extend_from_slice(b"\nChanged text.");
        write(&bundle.join("initialize.txt"), &revised["initialize.txt"]).unwrap();
        write_json(
            &bundle.join("manifest.json"),
            &instructions::manifest("second", &revised),
        )
        .unwrap();
        let changed = prepare_bundled(&root, &mut request, Some(online.clone())).unwrap();
        assert_eq!(changed.previous.as_ref(), Some(&online.current));
        assert_eq!(changed.current.tag, "v3.0.0");
        assert_eq!(changed.current.runtime.distribution_tag, "v2.0.0");
        assert_ne!(
            changed.current.instructions.content_id,
            online.current.instructions.content_id
        );

        // Both inventories verify independently, but the occupied build cannot
        // stand in for a different package with the same build and revision.
        write(&package.join("bin/inkscape-mcp"), b"different bytes").unwrap();
        publish("v2.0.0");
        assert!(prepare_bundled(&root, &mut request, Some(online)).is_err());
    }
    #[test]
    fn discovery_binds_bootstrap_identity_to_both_files_without_execution() {
        let (_temp, root, plan, _base) = journal();
        mkdir(&root.join("bin")).unwrap();
        let bytes = b"synthetic launcher presence; never execute";
        for name in ["inkscape-mcp", "inkscape-mcp-launcher"] {
            apply_file(&root.join("bin").join(name), bytes, 0o700).unwrap();
        }
        let old = installation_report(&root, &plan.selector);
        assert!(old["launcher_build"].is_null());
        assert!(old.get("bootstrap_damaged").is_none());
        write_json(&root.join("bootstrap.json"), &bootstrap_identity(bytes)).unwrap();
        let verified = installation_report(&root, &plan.selector);
        assert_eq!(verified["launcher_build"], env!("INKSCAPE_MCP_BUILD_ID"));
        apply_file(&root.join("bin/inkscape-mcp"), b"changed launcher", 0o700).unwrap();
        let damaged = installation_report(&root, &plan.selector);
        assert_eq!(damaged["bootstrap_damaged"], true);
        assert!(damaged["launcher_build"].is_null());
    }
    #[test]
    fn launcher_permission_repair_distinguishes_identical_bytes_and_recovers_original_mode() {
        for damaged in BOOTSTRAP_BINARIES {
            let (_temp, root, mut plan, base) = journal();
            let bytes = b"synthetic launcher; never execute";
            for name in BOOTSTRAP_BINARIES {
                let mode = if name == damaged { 0o640 } else { 0o700 };
                apply_file(&root.join(name), bytes, mode).unwrap();
            }
            // Legacy installs have no saved identity. Both discovery paths must
            // report the same problem without executing either file.
            assert_eq!(
                installation_report(&root, &plan.selector)["bootstrap_damaged"],
                true
            );
            write_json(&root.join("bootstrap.json"), &bootstrap_identity(bytes)).unwrap();
            let report = installation_report(&root, &plan.selector);
            assert_eq!(report["bootstrap_damaged"], true);
            assert!(report["launcher_build"].is_null());
            assert!(retained_installation(&root).is_err());

            plan.changes.clear();
            let path = root.join(damaged);
            add(&root, &base, &mut plan.changes, path.clone(), bytes, true).unwrap();
            assert!(
                plan.changes.is_empty(),
                "online Manager keeps its own policy"
            );
            stage_bootstrap(&root, &base, &mut plan.changes, bytes).unwrap();
            assert_eq!(plan.changes.len(), 1);
            let change = &plan.changes[0];
            assert_eq!(change.destination, path);
            assert_eq!(change.before.as_ref(), Some(&change.after));
            assert_eq!(change.state(&root).unwrap(), ChangeState::Before);
            assert_eq!(file_mode(&path).unwrap(), 0o640);

            write_activation_journal(&root, &plan).unwrap();
            apply_file(&path, bytes, change.published_mode(&root)).unwrap();
            assert_eq!(file_mode(&path).unwrap(), 0o740);
            assert_eq!(change.state(&root).unwrap(), ChangeState::Published);
            assert_eq!(
                installation_report(&root, &plan.selector)["launcher_build"],
                env!("INKSCAPE_MCP_BUILD_ID")
            );
            assert!(
                check_rollback_launchers(&root, &plan, &base)
                    .unwrap_err()
                    .contains("undo a launcher repair")
            );
            assert_eq!(file_mode(&path).unwrap(), 0o740);
            let mut healthy = Vec::new();
            stage_bootstrap(&root, &base, &mut healthy, bytes).unwrap();
            assert!(healthy.is_empty());

            // Preserve a third-party permissions edit instead of rolling over it.
            apply_file(&path, bytes, 0o700).unwrap();
            assert!(recover_locked(&root).is_err());
            assert_eq!(file_mode(&path).unwrap(), 0o700);
            apply_file(&path, bytes, change.published_mode(&root)).unwrap();
            assert!(recover_locked(&root).unwrap());
            assert_eq!(file_mode(&path).unwrap(), 0o640);
            assert_eq!(fs::read(&path).unwrap(), bytes);
            assert!(!recover_locked(&root).unwrap());
        }
    }

    #[test]
    fn every_publication_boundary_recovers_idempotently() {
        for boundary in 0..=2 {
            let (_temp, root, plan, base) = journal();
            for (i, c) in plan.changes.iter().enumerate().take(boundary) {
                apply_file(
                    &c.destination,
                    &read(&base.join(format!("after-{i}")), c.after.bytes).unwrap(),
                    c.published_mode(&root),
                )
                .unwrap();
                assert_eq!(file_mode(&c.destination).unwrap(), 0o600);
            }
            assert!(recover(&root).unwrap()["changed"].as_bool().unwrap());
            assert!(!recover(&root).unwrap()["changed"].as_bool().unwrap());
            assert_eq!(
                read(&root.join("settings.json"), 100).unwrap(),
                b"old settings"
            );
            assert!(!root.join("active.json").exists());
        }
    }
    #[test]
    fn edited_destination_bad_backup_and_forged_journal_refuse_before_restoration() {
        for scenario in ["edit", "backup", "destination", "duplicate", "symlink"] {
            let (_temp, root, mut plan, base) = journal();
            apply_file(&plan.changes[0].destination, b"new settings", 0o600).unwrap();
            match scenario {
                "edit" => write(&root.join("active.json"), b"later user edit").unwrap(),
                "backup" => write(&base.join("before-0"), b"damaged backup").unwrap(),
                "destination" => {
                    plan.changes[0].destination = root.parent().unwrap().join("foreign");
                    write_json(&root.join("installation-journal.json"), &plan).unwrap();
                }
                "duplicate" => {
                    plan.changes[1].destination = plan.changes[0].destination.clone();
                    write_json(&root.join("installation-journal.json"), &plan).unwrap();
                }
                "symlink" => {
                    std::os::unix::fs::symlink(root.join("settings.json"), root.join("active.json"))
                        .unwrap()
                }
                _ => unreachable!(),
            }
            assert!(recover(&root).is_err(), "{scenario}");
            assert_eq!(
                read(&root.join("settings.json"), 100).unwrap(),
                b"new settings"
            );
            assert!(root.join("installation-journal.json").exists());
        }
    }
    #[test]
    fn changed_installation_presence_stops_before_staging_even_for_legacy_migration() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let root = base.join("installation");
        let input = base.join("input");
        mkdir(&input).unwrap();
        apply_file(&input.join("inkscape"), b"never executed", 0o700).unwrap();
        let active = root.join("active.json");
        for expected in [true, false] {
            if !expected {
                write(&active, b"intervening installation").unwrap();
            }
            let request: Request = serde_json::from_value(json!({
                "package":input, "instructions":input,
                "workspace":input, "inkscape":input.join("inkscape"),
                "clients":["codex"], "channel":"stable",
                "expect_installed":expected, "legacy_source":input,
            }))
            .unwrap();
            assert!(
                prepare(&root, request)
                    .unwrap_err()
                    .contains("changed since inspection")
            );
            assert!(!root.join("staging").exists());
            assert!(!root.join("installation-prepared.json").exists());
        }
        assert_eq!(fs::read(active).unwrap(), b"intervening installation");
    }

    #[test]
    fn reload_only_when_a_skill_file_changes_in_configuration_mode() {
        let (_temp, root, mut plan, _) = journal();
        let skill = root.join("missing-skill");
        plan.skills.insert(skill.clone(), BTreeMap::new());
        assert!(!skill_files_changed(&plan));
        plan.changes[0].destination = skill.join("SKILL.md");
        assert!(skill_files_changed(&plan));
    }

    #[test]
    fn configuration_preserves_a_disconnect_since_inspection() {
        let request: Request = serde_json::from_value(json!({
            "package":"/package", "instructions":"/instructions",
            "workspace":"/workspace", "inkscape":"/inkscape",
            "clients":["codex", "claude"], "channel":"stable",
            "configure_only":true, "expected_connected":["codex"]
        }))
        .unwrap();
        assert!(request.keep_registration("codex", "selected").unwrap());
        for status in ["unconfigured", "existing", "stale", "uncertain"] {
            assert!(request.keep_registration("codex", status).is_err());
        }
        assert!(!request.keep_registration("claude", "unconfigured").unwrap());
    }

    #[test]
    fn configuration_requires_an_installation_and_explicit_path_changes() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let root = base.join("installation");
        let old = base.join("old");
        let new = base.join("new");
        let extra = base.join("other");
        for path in [&old, &new, &extra] {
            mkdir(path).unwrap();
            apply_file(&path.join("inkscape"), b"never executed", 0o700).unwrap();
        }
        let mut request: Request = serde_json::from_value(json!({
            "package":base.join("absent"), "instructions":base.join("absent"),
            "workspace":new, "inkscape":new.join("inkscape"),
            "clients":["codex"], "channel":"stable"
        }))
        .unwrap();
        assert_eq!(request.expect_installed, None);
        assert!(request.expected_connected.is_empty());
        assert!(!request.configure_only && !request.workspace_changed && !request.inkscape_changed);
        request.configure_only = true;
        assert!(
            prepare(&root, request)
                .unwrap_err()
                .contains("existing installation")
        );
        assert!(!root.exists());

        let mut request: Request = serde_json::from_value(json!({
            "package":base.join("absent"), "instructions":base.join("absent"),
            "workspace":new, "inkscape":new.join("inkscape"),
            "configure_only":true, "clients":["codex"], "channel":"stable"
        }))
        .unwrap();
        let mut settings = Settings {
            format: FORMAT,
            legacy_skill_owner: root.clone(),
            environment: BTreeMap::from([
                ("PATH".into(), format!("{}:/usr/bin:/bin", old.display())),
                (
                    "INKSCAPE_MCP_WORKSPACE_ROOTS".into(),
                    format!("{}:{}", old.display(), extra.display()),
                ),
                ("INKSCAPE_MCP_LIVE_ENABLED".into(), "false".into()),
                ("INKSCAPE_MCP_ENGINE_MODE".into(), "shell".into()),
                ("SENTRY_ENVIRONMENT".into(), "kept".into()),
            ]),
            skills: vec![],
        };
        let mut expected = settings.environment.clone();
        configure_profile(&mut settings, &request).unwrap();
        assert_eq!(settings.environment, expected);
        request.workspace_changed = true;
        configure_profile(&mut settings, &request).unwrap();
        expected.insert(
            "INKSCAPE_MCP_WORKSPACE_ROOTS".into(),
            format!("{}:{}", new.display(), extra.display()),
        );
        assert_eq!(settings.environment, expected);
        request.workspace_changed = false;
        request.workspace = old.clone();
        request.inkscape_changed = true;
        configure_profile(&mut settings, &request).unwrap();
        configure_profile(&mut settings, &request).unwrap();
        expected.insert(
            "PATH".into(),
            format!("{}:{}:/usr/bin:/bin", new.display(), old.display()),
        );
        assert_eq!(settings.environment, expected);
        assert_eq!(
            validate_configured_profile(&root, &settings).unwrap(),
            new.join("inkscape")
        );
        request.workspace_changed = true;
        request.workspace = base.join("two:roots");
        assert!(configure_profile(&mut settings, &request).is_err());
        request.workspace = base.join("linked");
        std::os::unix::fs::symlink(&old, &request.workspace).unwrap();
        configure_profile(&mut settings, &request).unwrap();
        assert!(validate_configured_profile(&root, &settings).is_err());
    }

    #[test]
    fn configuration_checks_unchanged_components_and_keeps_legacy_journals_readable() {
        let (_temp, root, mut plan, _) = journal();
        fs::remove_file(root.join("installation-journal.json")).unwrap();
        write_json(&root.join("active.json"), &plan.selector).unwrap();
        for name in ["bin/inkscape-mcp", "bin/inkscape-mcp-launcher"] {
            apply_file(&root.join(name), b"never executed", 0o700).unwrap();
        }
        plan.retained = Some(ConfigurationReview {
            baseline: retained_installation(&root).unwrap(),
            inkscape: root.parent().unwrap().join("inkscape"),
        });
        // Even a prepared plan cannot publish a selector in this mode.
        assert!(verify_observations(&root, &plan).is_err());
        plan.changes.pop();
        verify_observations(&root, &plan).unwrap();
        for name in [
            "active.json",
            "settings.json",
            "bin/inkscape-mcp",
            "bin/inkscape-mcp-launcher",
        ] {
            let path = root.join(name);
            let original = fs::read(&path).unwrap();
            fs::write(&path, b"edited").unwrap();
            assert!(verify_observations(&root, &plan).is_err(), "{name}");
            fs::write(&path, original).unwrap();
        }
        for name in ["bootstrap.json", "transaction.json", "manager-journal.json"] {
            let path = root.join(name);
            write(&path, b"new").unwrap();
            assert!(verify_observations(&root, &plan).is_err(), "{name}");
            fs::remove_file(path).unwrap();
        }
        verify_observations(&root, &plan).unwrap();
        plan.observations.insert(root.join("config"), None);
        plan.skills
            .insert(root.join("missing-skill"), BTreeMap::new());
        plan.missing_sources.push(root.join("missing-source"));
        write_activation_journal(&root, &plan).unwrap();
        let journal: Value =
            super::super::storage::json(&root.join("installation-journal.json")).unwrap();
        assert_eq!(
            journal,
            json!({
                "format": plan.format, "id": plan.id,
                "changes": plan.changes, "selector": plan.selector
            })
        );
        apply_file(&root.join("settings.json"), b"new settings", 0o600).unwrap();
        assert!(recover_locked(&root).unwrap());
        assert!(!recover_locked(&root).unwrap());
        assert_eq!(
            fs::read(root.join("settings.json")).unwrap(),
            b"old settings"
        );
        assert_eq!(selector(&root).unwrap(), plan.selector);
    }

    #[test]
    fn path_overlap_and_unknown_request_fields_refuse() {
        assert!(serde_json::from_value::<Request>(json!({"shell":"anything"})).is_err());
        assert!(ancestor(Path::new("/tmp/../escape")).is_err());
        assert!(ancestor(Path::new("relative")).is_err());
    }
}
