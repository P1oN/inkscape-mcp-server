//! Explicit per-user Manager relocation. Never replaces a running destination app.
mod cleanup;
use super::{
    installer, instructions::guarded, manager_release as release, manifests::*, storage::*,
};
pub use cleanup::{PreparationKind, cancel_preparation};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
#[cfg(target_os = "macos")]
use std::time::{Duration, Instant};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
};
const APP: &str = "Inkscape MCP Manager.app";
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    format: u32,
    id: String,
    source: PathBuf,
    stage: PathBuf,
    target: PathBuf,
    backup: PathBuf,
    before: Option<BTreeMap<String, FileIdentity>>,
    after: BTreeMap<String, FileIdentity>,
    #[serde(default)]
    online: Option<Online>,
    // Only after an explicit cancellation and full stage verification. Omit
    // this field on all normal plans to preserve existing activation hashes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    retiring: Option<(u64, u64)>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Online {
    manifest: release::Manifest,
    channel: String,
    profile: BTreeMap<String, PathBuf>,
    observations: BTreeMap<PathBuf, Option<FileIdentity>>,
    bootstrap: Vec<installer::Change>,
    helper: FileIdentity,
    baseline_healthy: bool,
}
fn parent() -> Result<PathBuf> {
    Ok(PathBuf::from(std::env::var_os("HOME").ok_or("HOME missing")?).join("Applications"))
}
fn present(path: &Path) -> bool {
    path.exists() || path.is_symlink()
}
fn other_location(source: &Path, user: &Path, system: &Path) -> Option<PathBuf> {
    if source == user.join(APP) {
        Some(system.join(APP))
    } else if source == system.join(APP) {
        Some(user.join(APP))
    } else {
        None
    }
}
fn installed_location(source: &Path, per_user_parent: &Path) -> bool {
    other_location(source, per_user_parent, Path::new("/Applications")).is_some()
}
// A second directory is a display hint, never a verified app or an update target.
fn installed_status(source: &Path, user: &Path, system: &Path) -> Value {
    use std::os::unix::fs::MetadataExt;
    let identity = |path: &Path| {
        super::instructions::guarded_read(path).ok()?;
        let meta = cleanup::directory(path).ok()?.metadata().ok()?;
        Some((meta.dev(), meta.ino()))
    };
    let mut status = json!({"manager_ready":true,"manager_application":source});
    if let Some(other) = other_location(source, user, system)
        && let Some(path) = other.to_str()
        && let (Some(running), Some(neighbor)) = (identity(source), identity(&other))
        && running != neighbor
    {
        status["other_manager_application"] = json!(path);
    }
    status
}
// Opening Manager from a DMG runs the per-user installer. Finder's shortcut
// points to the system folder. Never install beside a copy there.
fn check_relocation(
    target: &Path,
    system_parent: &Path,
    trusted: impl FnOnce(&Path) -> bool,
) -> Result<()> {
    let system = system_parent.join(APP);
    match fs::symlink_metadata(&system) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Ok(meta) if meta.is_dir() && present(target) => {
            return Err("Inkscape MCP Manager.app exists in both /Applications and ~/Applications. Check both locations in Finder before updating.".into());
        }
        Ok(meta) if meta.is_dir() && trusted(&system) => {
            return Err(format!(
                "Manager is already at {}. Quit Manager, drag the new app into /Applications in Finder and choose Replace. If you lack permission, ask your administrator.",
                system.display()
            ));
        }
        _ => {}
    }
    Err(format!(
        "Could not verify {}. Check that location in Finder. No new copy was installed.",
        system.display()
    ))
}
fn check_system_copy(source: &Path, target: &Path) -> Result<()> {
    check_relocation(target, Path::new("/Applications"), |system| {
        verify(system).is_ok()
            && [source, system].into_iter().all(|app| {
                matches!(
                    crate::client_management::signature_team(app),
                    Ok(Some(team)) if team == release::PUBLISHER
                )
            })
    })
}
pub(super) fn destination_parent(path: &Path) -> Result<()> {
    if path != Path::new("/Applications") {
        return guarded(path);
    }
    use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !cfg!(target_os = "macos")
        || !meta.is_dir()
        || meta.uid() != 0
        || meta.gid() != 80
        || meta.mode() & 0o002 != 0
    {
        return Err("unsafe system Applications directory".into());
    }
    let name = std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
    if unsafe { libc::access(name.as_ptr(), libc::W_OK | libc::X_OK) } != 0 {
        return Err("The Manager in /Applications cannot be replaced by this user. Ask its administrator to update it; no competing installation was created.".into());
    }
    Ok(())
}
fn base(root: &Path, plan: &Plan) -> PathBuf {
    root.join("backups").join(&plan.id)
}
fn profile() -> Result<BTreeMap<String, PathBuf>> {
    let mut values = BTreeMap::new();
    for name in ["HOME", "CODEX_HOME", "CFFIXED_USER_HOME"] {
        if let Some(value) = std::env::var_os(name) {
            let path = PathBuf::from(value);
            if !path.is_absolute() {
                return Err("Manager profile path must be absolute".into());
            }
            values.insert(name.into(), path);
        }
    }
    Ok(values)
}
fn observations(root: &Path) -> Result<BTreeMap<PathBuf, Option<FileIdentity>>> {
    ["active.json", "settings.json", "manager-last.json"]
        .into_iter()
        .map(|name| {
            let path = root.join(name);
            Ok((path.clone(), installer::optional(&path)?))
        })
        .collect()
}
fn installed_bootstrap_identity(root: &Path) -> Option<super::install::BootstrapIdentity> {
    let saved: super::install::BootstrapIdentity = json(&root.join("bootstrap.json")).ok()?;
    if saved.format != 1 || !identifier(&saved.build_id) || !identifier(&saved.source_revision) {
        return None;
    }
    for name in ["bin/inkscape-mcp", "bin/inkscape-mcp-launcher"] {
        if installer::optional(&root.join(name)).ok()?? != saved.executable {
            return None;
        }
    }
    Some(saved)
}
fn no_other_transaction(root: &Path) -> Result<()> {
    for name in [
        "installation-journal.json",
        "transaction.json",
        "manager-journal.json",
    ] {
        if !absent(&root.join(name)) {
            return Err(format!("Recover {name} before preparing a Manager update."));
        }
    }
    Ok(())
}
fn absent(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}
fn verify_last(root: &Path) -> Result<()> {
    if present(&root.join("manager-last.json")) {
        load(root, "manager-last.json")?;
    }
    Ok(())
}
fn commit_manager_journal(root: &Path) -> Result<()> {
    verify_last(root)?;
    // A single rename is the commit decision. Never leave a new success record
    // beside a still-recoverable journal after a process/power interruption.
    fs::rename(
        root.join("manager-journal.json"),
        root.join("manager-last.json"),
    )
    .map_err(|e| e.to_string())?;
    sync_dir(root)
}
fn acknowledged(root: &Path, review: &str) -> bool {
    json::<Plan>(&root.join("manager-last.json"))
        .ok()
        .and_then(|p| serde_json::to_vec(&p).ok())
        .is_some_and(|bytes| FileIdentity::of(&bytes).sha256 == review)
}
/// Read only the committed online update's identities. Never open a path from
/// an old plan or inspect a different profile to reconstruct its prior version.
pub(super) fn saved_update(root: &Path, bytes: &[u8]) -> Option<(String, String)> {
    let plan: Plan = serde_json::from_slice(bytes).ok()?;
    plan_parent(&plan).ok()?;
    let online = plan.online?;
    let before = plan.before?.remove(release::EXECUTABLE)?;
    before.validate(128 * 1024 * 1024).ok()?;
    online.manifest.validate().ok()?;
    if uuid::Uuid::parse_str(&plan.id).is_err()
        || plan.target != plan.source
        || plan.after != online.manifest.files
        || !matches!(online.channel.as_str(), "stable" | "prerelease")
        || online.observations.len() != 3
        || ["active.json", "settings.json", "manager-last.json"]
            .iter()
            .any(|name| !online.observations.contains_key(&root.join(name)))
    {
        return None;
    }
    Some((before.sha256, online.manifest.tag))
}
fn actor_supports(pair: &super::install::Pair) -> bool {
    pair.runtime.format == FORMAT
        && pair.instructions.format == FORMAT
        && pair.runtime.text_interface == TEXT_INTERFACE
        && pair.instructions.text_interface == TEXT_INTERFACE
        && pair.runtime.helper_protocol == HELPER_PROTOCOL
        && pair.runtime.launcher_minimum <= LAUNCHER_VERSION
        && pair.instructions.launcher_minimum <= LAUNCHER_VERSION
}
fn probe_with_current_actor(root: &Path) -> Result<()> {
    if let Ok(selected) = super::install::selector(root)
        && actor_supports(&selected.current)
    {
        runtime_health(root)?;
    }
    // An installation already requiring the target bootstrap is probed by that
    // verified new helper during finish_online, before its mandatory acknowledgment.
    Ok(())
}
fn runtime_health(root: &Path) -> Result<()> {
    let selected = super::install::selector(root)?;
    let settings: super::install::Settings = json(&root.join("settings.json"))?;
    settings.validate()?;
    if !actor_supports(&selected.current) {
        return Err("selected runtime requires a different bootstrap".into());
    }
    #[cfg(target_os = "macos")]
    if let Some(team) = crate::client_management::signature_team(
        &std::env::current_exe().map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?
    {
        // A Manager-only review must not execute an unsigned/foreign legacy
        // runtime discovered in a damaged root. Preserve it as unverified.
        let executable = crate::runtime_layout::binary(
            &crate::runtime_layout::library(&super::install::runtime_path(
                root,
                &selected.current,
            )?),
            "inkscape-mcp",
        );
        if crate::client_management::signature_team(&executable)
            .map_err(|e| e.to_string())?
            .as_deref()
            != Some(team.as_str())
        {
            return Err("installed runtime publisher is unverified; health probe skipped".into());
        }
    }
    super::install::probe(root, &selected.current, &settings)
}
fn sync_stage(app: &Path) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut pending = vec![app.to_owned()];
    let mut dirs = vec![];
    let mut visited = 0;
    while let Some(path) = pending.pop() {
        visited += 1;
        if visited > 50000 {
            return Err("Manager stage exceeds sync entry limit".into());
        }
        super::instructions::guarded_read(&path)?;
        let metadata = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if metadata.is_dir() {
            dirs.push(path.clone());
            for entry in fs::read_dir(&path).map_err(|e| e.to_string())? {
                pending.push(entry.map_err(|e| e.to_string())?.path());
            }
        } else if metadata.is_file() {
            fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&path)
                .and_then(|f| f.sync_all())
                .map_err(|e| e.to_string())?;
        } else {
            return Err("Manager stage contains a link or special file".into());
        }
    }
    for dir in dirs.into_iter().rev() {
        sync_dir(&dir)?;
    }
    Ok(())
}
fn preserves_selection(root: &Path, manifest: &release::Manifest) -> Result<()> {
    release::RetainedSelection::read(root).check(manifest)
}

/// Explicit staging only. Downloads do not change selected components or profiles.
pub fn prepare_online(
    root: &Path,
    transport: &impl super::download::Transport,
    channel: &str,
    major: u32,
) -> Result<Value> {
    let source = current_app()?;
    if !installed_location(&source, &parent()?) {
        return Err("Install this Manager application before updating it online.".into());
    }
    verify(&source)?;
    let manifest =
        release::discover_newer(root, transport, channel, major, &release::info(&source)?)?
            .ok_or("No Manager update on this channel.")?;
    if !release::eligible(&manifest, &release::info(&source)?) {
        return Err("No newer Manager build on this channel.".into());
    }
    if crate::client_management::signature_team(&source)
        .map_err(|e| e.to_string())?
        .as_deref()
        != Some(release::PUBLISHER)
    {
        return Err("Online Manager updates require the trusted Developer ID distribution.".into());
    }
    prepare_online_verified(
        root,
        &source,
        manifest,
        channel,
        transport,
        &std::env::current_exe().map_err(|e| e.to_string())?,
    )
}
fn prepare_online_verified(
    root: &Path,
    source: &Path,
    manifest: release::Manifest,
    channel: &str,
    transport: &impl super::download::Transport,
    actor: &Path,
) -> Result<Value> {
    let parent = source.parent().ok_or("Manager parent missing")?;
    destination_parent(parent)?;
    mkdir(root)?;
    let lock = Lock::acquire(root)?;
    let _app_lock = Lock::manager(parent)?;
    no_other_transaction(root)?;
    verify_last(root)?;
    preserves_selection(root, &manifest)?;
    if pending_preparation(root)? {
        // An interrupted confirmation can be reopened by a new Manager
        // process. Never replace another review's only ownership record.
        let plan = load(root, "manager-prepared.json")?;
        if plan.target != source
            || !plan
                .online
                .as_ref()
                .is_some_and(|online| online.manifest == manifest && online.channel == channel)
        {
            return Err(pending_message(&plan));
        }
        let online = plan.online.as_ref().ok_or("Missing Manager release.")?;
        if FileIdentity::of(&super::instructions::read(actor, 128 * 1024 * 1024)?) != online.helper
        {
            return Err(pending_message(&plan));
        }
        idle(&base(root, &plan))?;
        idle(&plan.stage)?;
        let review = review_id(&plan)?;
        verify_prepared(root, &plan, &review)?;
        require_current_plan(root, &plan)?;
        let response = online_review(root, &plan, &review)?;
        mark_prepared(root, &plan)?;
        return Ok(response);
    }
    let observed = observations(root)?;
    // Network, code-signing and stage fsync must not starve offline MCP launches.
    // The app lock still serializes competing preparations of this destination.
    let _staging_lock = Lock::staging(root)?;
    drop(lock);
    // A broken/incomplete installation must not prevent updating Manager. Review
    // distinguishes its preserved state from a verified working baseline.
    let baseline_healthy = runtime_health(root).is_ok();
    let before = inventory(source, 512 * 1024 * 1024)?;
    let id = uuid::Uuid::new_v4().to_string();
    let base = root.join("backups").join(&id);
    mkdir(&base)?;
    let bytes = super::download::asset(transport, &manifest.tag, &manifest.asset)?;
    let archive = base.join("download.tar.gz");
    write(&archive, &bytes)?;
    let unpack = cleanup::unpack(&archive, &base)?;
    let extracted = unpack.path().join("inkscape-mcp-launcher").join(APP);
    release::verify(&extracted, &manifest)?;
    // The standalone legacy bootstrap asset must be the very same signed helper.
    if installer::optional(
        &unpack
            .path()
            .join("inkscape-mcp-launcher/bin/inkscape-mcp-launcher"),
    )? != Some(manifest.bootstrap.executable.clone())
    {
        return Err("Manager archive bootstrap differs".into());
    }
    let stage = parent.join(format!(".inkscape-mcp-manager-stage-{id}.app"));
    let staging = cleanup::Scratch::create(&stage, Some(&manifest.files))?;
    // App publication is adjacent to its destination even when the selected MCP
    // installation is on another volume. Bootstrap backups stay with that root.
    if parent == Path::new("/Applications") {
        crate::client_management::bounded_output(
            Command::new("/usr/bin/ditto")
                .args(["--rsrc", "--extattr"])
                .arg(&extracted)
                .arg(&stage),
            8192,
        )
        .map_err(|e| e.to_string())?;
    } else {
        copy_tree(&extracted, &stage, 512 * 1024 * 1024)?;
    }
    release::verify(&stage, &manifest)?;
    // ditto preserves app metadata but does not promise durability. Sync every
    // checked file and directory, including permissions/xattrs, before journaling.
    sync_stage(&stage)?;
    if inventory(&extracted, 512 * 1024 * 1024)? != manifest.files {
        return Err("Manager changed during staging.".into());
    }
    unpack.close()?;
    sync_dir(parent)?;
    let _lock = Lock::acquire(root)?;
    no_other_transaction(root)?;
    if let Some(other) = pending_plan(root)? {
        return Err(pending_message(&other));
    }
    verify_last(root)?;
    preserves_selection(root, &manifest)?;
    if observations(root)? != observed || inventory(source, 512 * 1024 * 1024)? != before {
        return Err("Installation changed during Manager staging; review again.".into());
    }
    let mut bootstrap = Vec::new();
    // A fresh or runtime-only root has no permanent bootstrap to upgrade. Never
    // manufacture settings.json or select the offline runtime as a side effect.
    if [
        "bin/inkscape-mcp",
        "bin/inkscape-mcp-launcher",
        "bootstrap.json",
    ]
    .iter()
    .any(|n| root.join(n).exists() || root.join(n).is_symlink())
    {
        let bytes = super::instructions::read(&stage.join(release::HELPER), 128 * 1024 * 1024)?;
        for name in ["bin/inkscape-mcp-launcher", "bin/inkscape-mcp"] {
            installer::add(root, &base, &mut bootstrap, root.join(name), &bytes, true)?;
        }
        installer::add(
            root,
            &base,
            &mut bootstrap,
            root.join("bootstrap.json"),
            &serde_json::to_vec_pretty(&manifest.bootstrap).map_err(|e| e.to_string())?,
            false,
        )?;
    }
    let helper = super::instructions::read(actor, 128 * 1024 * 1024)?;
    installer::apply_file(&base.join("activation-helper"), &helper, 0o700)?;
    let plan = Plan {
        format: 1,
        id: id.clone(),
        source: source.into(),
        stage: stage.clone(),
        target: source.into(),
        backup: parent.join(format!(".inkscape-mcp-manager-backup-{id}.app")),
        before: Some(before),
        after: manifest.files.clone(),
        retiring: None,
        online: Some(Online {
            manifest,
            channel: channel.into(),
            profile: profile()?,
            observations: observed,
            bootstrap,
            helper: FileIdentity::of(&helper),
            baseline_healthy,
        }),
    };
    if observations(root)? != plan.online.as_ref().unwrap().observations
        || inventory(source, 512 * 1024 * 1024)? != *plan.before.as_ref().unwrap()
    {
        return Err("Installation changed during Manager staging; review again.".into());
    }
    let response = online_review(root, &plan, &review_id(&plan)?)?;
    // Publish the prepared plan last, once all fallible checks are complete.
    mark_prepared(root, &plan)?;
    write_json(&root.join("manager-prepared.json"), &plan)?;
    staging.keep();
    Ok(response)
}

fn mark_prepared(root: &Path, plan: &Plan) -> Result<()> {
    let recovery = root.join("manager-recovery.json");
    let reopened = if absent(&recovery) {
        false
    } else {
        cleanup::regular(&recovery)?;
        json::<Value>(&recovery)? == json!({"state":"recovered","preparation_id":plan.id})
    };
    write_json(
        &root.join("manager-outcome.json"),
        &prepared_receipt(&plan.id, reopened),
    )
}

fn prepared_receipt(id: &str, reopened: bool) -> Value {
    let mut receipt = json!({"state":"prepared","preparation_id":id});
    if reopened {
        receipt["reviewed_after_recovery"] = json!(true);
    }
    receipt
}

fn online_review(root: &Path, plan: &Plan, review: &str) -> Result<Value> {
    let online = plan.online.as_ref().ok_or("Missing Manager release.")?;
    Ok(json!({
        "manager_online_prepared": true, "preparation_id": plan.id, "review_id": review,
        "manager_application": plan.source, "manager_stage": plan.stage,
        "activation_helper": base(root, plan).join("activation-helper"),
        "installed_manager": release::info(&plan.source)?,
        "installed_bootstrap": installed_bootstrap_identity(root),
        "target_manager": online.manifest,
        "bootstrap_changes": online.bootstrap.iter().map(|c|json!({"destination":c.destination,"from":c.before,"to":c.after})).collect::<Vec<_>>(),
        "baseline_healthy": online.baseline_healthy, "restart_required": true
    }))
}

fn review_id(plan: &Plan) -> Result<String> {
    Ok(FileIdentity::of(&serde_json::to_vec(plan).map_err(|e| e.to_string())?).sha256)
}

fn verify_prepared(root: &Path, plan: &Plan, review: &str) -> Result<()> {
    if review_id(plan)? != review {
        return Err("Manager review changed; prepare again.".into());
    }
    let online = plan.online.as_ref().ok_or("not an online update")?;
    if present(&plan.backup) {
        return Err("Manager backup destination appeared after Review; preserved.".into());
    }
    verify_last(root)?;
    preserves_selection(root, &online.manifest)?;
    if online.profile != profile()? {
        return Err("Manager profile changed after review.".into());
    }
    if observations(root)? != online.observations {
        return Err("Installation changed after Manager review.".into());
    }
    for c in &online.bootstrap {
        if installer::optional(&c.destination)? != c.before {
            return Err("Bootstrap changed after Manager review.".into());
        }
    }
    if inventory(&plan.target, 512 * 1024 * 1024)?
        != *plan.before.as_ref().ok_or("missing Manager baseline")?
    {
        return Err("Manager destination changed after review.".into());
    }
    release::verify(&plan.stage, &online.manifest)
}

/// An activation helper can start before cancellation takes the lock. Never
/// publish its cached plan if the active review was replaced in the meantime.
fn require_current_plan(root: &Path, plan: &Plan) -> Result<()> {
    if super::instructions::read(&root.join("manager-prepared.json"), 2 * 1024 * 1024)?
        != serde_json::to_vec_pretty(plan).map_err(|e| e.to_string())?
    {
        return Err("Manager preparation changed; review again.".into());
    }
    Ok(())
}

/// The relocating helper may have stopped after publishing the new app. Only
/// the verified target can acknowledge that move. Never move a running bundle.
fn acknowledge_relocation(root: &Path, plan: &Plan) -> Result<()> {
    let limit = 1024 * 1024 * 1024;
    let expected = serde_json::to_vec_pretty(plan).map_err(|e| e.to_string())?;
    if plan.online.is_some()
        || !plan.source.is_absolute()
        || plan
            .source
            .components()
            .any(|c| c == std::path::Component::ParentDir)
        || plan.source == plan.target
        || plan.source == plan.stage
        || plan.source == plan.backup
        || !absent(&plan.stage)
        || inventory(&plan.target, limit)? != plan.after
        || match &plan.before {
            Some(before) => inventory(&plan.backup, limit)? != *before,
            None => !absent(&plan.backup),
        }
        || super::instructions::read(&root.join("manager-prepared.json"), 2 * 1024 * 1024)?
            != expected
        || super::instructions::read(&root.join("manager-journal.json"), 2 * 1024 * 1024)?
            != expected
    {
        return Err("Manager files changed during relocation; journal preserved.".into());
    }
    fs::remove_file(root.join("manager-journal.json")).map_err(|e| e.to_string())?;
    sync_dir(root)
}

/// A verified new Manager acknowledges actual startup. The installation lock
/// is held by prepare; load validates the names and exact destination first.
fn finish_startup(root: &Path, source: &Path, user: &Path) -> Result<Option<Value>> {
    if !present(&root.join("manager-journal.json")) {
        return Ok(None);
    }
    let plan = load(root, "manager-journal.json")?;
    if source != plan.target {
        return Ok(None);
    }
    let _app_lock = Lock::manager(source.parent().unwrap())?;
    let mut result = installed_status(source, user, Path::new("/Applications"));
    let Some(online) = &plan.online else {
        verify(source)?;
        acknowledge_relocation(root, &plan)?;
        return Ok(Some(result));
    };
    release::verify(source, &online.manifest)?;
    if observations(root)? != online.observations {
        return Err("Installation changed during Manager restart; journal preserved.".into());
    }
    for c in &online.bootstrap {
        let actual = installer::optional(&c.destination)?;
        if actual != c.before && actual != Some(c.after.clone()) {
            return Err("Bootstrap changed after interruption; preserved.".into());
        }
    }
    for (i, c) in online.bootstrap.iter().enumerate() {
        if installer::optional(&c.destination)? != Some(c.after.clone()) {
            installer::apply_file(
                &c.destination,
                &super::instructions::read(
                    &base(root, &plan).join(format!("after-{i}")),
                    c.after.bytes,
                )?,
                c.mode,
            )?;
        }
    }
    let health = runtime_health(root);
    if online.baseline_healthy {
        health.as_ref().map_err(|e| e.clone())?;
    }
    let healthy = health.is_ok();
    commit_manager_journal(root)?;
    result["manager_update_completed"] = json!(true);
    result["runtime_warning"] = json!(if healthy {
        None
    } else {
        Some(
            "Manager updated. The existing MCP installation needs verification or repair. Choose Review changes.",
        )
    });
    Ok(Some(result))
}

pub fn recover_online(root: &Path) -> Result<bool> {
    if !present(&root.join("manager-journal.json")) {
        return Ok(false);
    }
    let plan = load(root, "manager-journal.json")?;
    let _app_lock = Lock::manager(plan.target.parent().unwrap())?;
    idle(&plan.target)?;
    recover_plan(root, &plan)?;
    Ok(true)
}

fn publish_files(
    root: &Path,
    plan: &Plan,
    mut checkpoint: impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    if present(&plan.backup) {
        return Err("Manager backup destination already exists; preserved.".into());
    }
    #[cfg(target_os = "macos")]
    {
        idle(&plan.target)?;
        idle(&plan.stage)?;
    }
    fs::rename(&plan.target, &plan.backup).map_err(|e| e.to_string())?;
    sync_dir(plan.target.parent().unwrap())?;
    checkpoint("app-backup")?;
    fs::rename(&plan.stage, &plan.target).map_err(|e| e.to_string())?;
    sync_dir(plan.target.parent().unwrap())?;
    checkpoint("app-publish")?;
    if let Some(online) = &plan.online {
        for (i, c) in online.bootstrap.iter().enumerate() {
            installer::apply_file(
                &c.destination,
                &super::instructions::read(
                    &base(root, plan).join(format!("after-{i}")),
                    c.after.bytes,
                )?,
                c.mode,
            )?;
            checkpoint(&format!("bootstrap-{i}"))?;
        }
    }
    Ok(())
}

// A rejected launch has not taken ownership of the review. Its caller gets the
// error directly and may still cancel. After handoff the UI and pipe can be gone.
pub fn activate_online(root: &Path, review: &str, parent_pid: i32) -> Result<Value> {
    let mut handed_off = false;
    let result = activate_reviewed(root, review, parent_pid, &mut handed_off);
    if handed_off {
        let _ = record_outcome(root, review, &result);
    }
    result
}

fn record_outcome(root: &Path, review: &str, result: &Result<Value>) -> Result<()> {
    // Restart drops the installation lock. A later review or cancellation
    // must win over a delayed result from a previous coordinator.
    guarded(&root.join("update.lock"))?;
    let _lock = startup_lock(root)?;
    cleanup::regular(&root.join("manager-prepared.json"))?;
    let plan: Plan = json(&root.join("manager-prepared.json"))?;
    if plan.online.is_none() || review_id(&plan)? != review {
        return Ok(());
    }
    let status = match result {
        Ok(value) => value.clone(),
        Err(error) => json!({"error":error,"preparation_id":plan.id}),
    };
    write_json(&root.join("manager-outcome.json"), &status)
}

fn activate_reviewed(
    root: &Path,
    review: &str,
    parent_pid: i32,
    handed_off: &mut bool,
) -> Result<Value> {
    #[cfg(target_os = "macos")]
    {
        let plan = load(root, "manager-prepared.json")?;
        if parent_pid <= 1
            || executable(parent_pid) != Some(plan.source.join(release::EXECUTABLE))
            || std::env::current_exe().map_err(|e| e.to_string())?
                != base(root, &plan).join("activation-helper")
        {
            return Err("Manager activation process identity differs.".into());
        }
        let lock = Lock::acquire(root)?;
        let app_lock = Lock::manager(plan.target.parent().unwrap())?;
        no_other_transaction(root)?;
        require_current_plan(root, &plan)?;
        verify_prepared(root, &plan, review)?;
        idle_except(&plan.target, Some(parent_pid))?;
        // The UI exits only once this retained helper holds both locks and has
        // revalidated the whole review. Refusals leave the confirming UI open.
        println!(
            "{}",
            json!({"manager_activation_ready":true,"review_id":review})
        );
        std::io::Write::flush(&mut std::io::stdout()).map_err(|e| e.to_string())?;
        *handed_off = true;
        let deadline = Instant::now() + Duration::from_secs(30);
        while let Some(path) = executable(parent_pid) {
            if path != plan.source.join(release::EXECUTABLE) {
                return Err("Confirming Manager identity changed.".into());
            }
            if Instant::now() >= deadline {
                return Err("Confirming Manager did not exit; no files replaced.".into());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        idle(&plan.target)?;
        verify_prepared(root, &plan, review)?;
        if present(&plan.backup) {
            return Err("Manager backup destination already exists; preserved.".into());
        }
        idle(&plan.target)?;
        idle(&plan.stage)?;
        write_json(&root.join("manager-journal.json"), &plan)?;
        let publication = (|| {
            publish_files(root, &plan, |_| Ok(()))?;
            let online = plan.online.as_ref().unwrap();
            release::verify(&plan.target, &online.manifest)?;
            // Authorize the new permanent bootstrap for the retained runtime, using
            // the existing signer-bound receipts and genuine MCP probe.
            if online.baseline_healthy {
                probe_with_current_actor(root)?;
            }
            Ok(())
        })();
        if let Err(error) = publication {
            recover_plan(root, &plan)?;
            drop(app_lock);
            drop(lock);
            let _ = reopen(root, &plan);
            return Err(error);
        }
        drop(app_lock);
        drop(lock);
        let restart = reopen(root, &plan);
        if restart.is_ok() {
            let deadline = Instant::now() + Duration::from_secs(30);
            while present(&root.join("manager-journal.json")) && Instant::now() < deadline {
                if acknowledged(root, review) {
                    return Ok(json!({"manager_ready":true,"manager_application":plan.target}));
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            if acknowledged(root, review) {
                return Ok(json!({"manager_ready":true,"manager_application":plan.target}));
            }
            if !present(&root.join("manager-journal.json")) {
                return Err("Manager update ended without its matching startup acknowledgment, possibly because offline recovery restored the previous app. Review the retained Manager outcome/backups before retrying.".into());
            }
        }
        let lock = Lock::acquire(root)?;
        let app_lock = Lock::manager(plan.target.parent().unwrap())?;
        if acknowledged(root, review) {
            return Ok(json!({"manager_ready":true,"manager_application":plan.target}));
        }
        require_current_plan(root, &plan)?;
        // Never roll back underneath a Manager that did start but could not ack.
        idle(&plan.target).map_err(|_| "The new Manager started but did not acknowledge activation. Close it and choose recovery; manager-journal.json and the previous app/bootstrap were retained.".to_string())?;
        recover_plan(root, &plan)?;
        drop(app_lock);
        drop(lock);
        let _ = reopen(root, &plan);
        Err("Manager restart failed; the previous Manager/bootstrap were restored. Retry the prepared update.".into())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (root, review, parent_pid, handed_off);
        Err("Manager updates require macOS".into())
    }
}
#[cfg(target_os = "macos")]
fn reopen(root: &Path, plan: &Plan) -> Result<()> {
    let online = plan.online.as_ref().ok_or("online context missing")?;
    let mut command = Command::new("/usr/bin/open");
    command.args(["-n", "-a"]).arg(&plan.target);
    for (name, path) in &online.profile {
        let mut value = std::ffi::OsString::from(format!("{name}="));
        value.push(path);
        command.arg("--env").arg(value);
    }
    command
        .args(["--args", "-InstallationDirectory"])
        .arg(root)
        .arg("-UpdateChannel")
        .arg(&online.channel);
    crate::client_management::bounded_output(&mut command, 8192).map_err(|e| e.to_string())?;
    Ok(())
}
pub fn current_app() -> Result<PathBuf> {
    // Launch Services can spell the system /var alias even when the app was
    // prepared at its canonical /private/var location. Resolve only our running
    // executable, never an untrusted destination supplied by a client.
    let exe = std::env::current_exe()
        .and_then(|p| p.canonicalize())
        .map_err(|e| e.to_string())?;
    let contents = exe
        .parent()
        .filter(|p| p.file_name().is_some_and(|n| n == "Helpers"))
        .and_then(Path::parent)
        .ok_or("Manager relocation requires the bundled installer")?;
    if contents.file_name().is_none_or(|n| n != "Contents") {
        return Err("invalid Manager bundle".into());
    }
    Ok(contents
        .parent()
        .ok_or("invalid Manager bundle")?
        .to_owned())
}
fn verify(app: &Path) -> Result<()> {
    let info = super::instructions::read(&app.join("Contents/Info.plist"), 1024 * 1024)?;
    let info = plist::Value::from_reader(std::io::Cursor::new(info)).map_err(|e| e.to_string())?;
    if info
        .as_dictionary()
        .and_then(|d| d.get("CFBundleIdentifier"))
        .and_then(plist::Value::as_string)
        != Some("org.inkscape-mcp.manager")
    {
        return Err(
            "destination is not a managed Inkscape MCP Manager application; preserved".into(),
        );
    }
    crate::client_management::bounded_output(
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(app),
        8192,
    )
    .map_err(|_| "Manager signature verification failed".to_string())?;
    Ok(())
}
fn copy_verified_app(source: &Path, target: &Path) -> Result<()> {
    copy_tree(source, target, 1024 * 1024 * 1024)?;
    verify(target)
}

pub(super) fn snapshot_current(target: &Path) -> Result<PathBuf> {
    let source = current_app()?;
    copy_verified_app(&source, target)?;
    Ok(source)
}
#[cfg(target_os = "macos")]
#[link(name = "proc")]
unsafe extern "C" {
    fn proc_listallpids(buffer: *mut libc::c_void, buffersize: libc::c_int) -> libc::c_int;
    fn proc_pidpath(pid: libc::c_int, buffer: *mut libc::c_void, buffersize: u32) -> libc::c_int;
}
#[cfg(target_os = "macos")]
fn process_path(path: &Path) -> PathBuf {
    // Launch Services can report /var for a translocated process, while
    // current_app() resolves our own executable under /private/var.
    match path.strip_prefix("/var") {
        Ok(rest) => Path::new("/private/var").join(rest),
        Err(_) => path.to_owned(),
    }
}
#[cfg(target_os = "macos")]
fn executable(pid: i32) -> Option<PathBuf> {
    let mut bytes = vec![0u8; 4096];
    let length = unsafe { proc_pidpath(pid, bytes.as_mut_ptr().cast(), bytes.len() as u32) };
    if length <= 0 {
        return None;
    }
    let end = bytes.iter().position(|b| *b == 0)?;
    Some(process_path(Path::new(
        std::str::from_utf8(&bytes[..end]).ok()?,
    )))
}
/// Check executable paths (including nested helpers), excluding this process.
pub(super) fn idle(target: &Path) -> Result<()> {
    idle_except(target, None)
}
fn idle_except(target: &Path, allowed_pid: Option<i32>) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        let target = process_path(target);
        let mut pids = vec![0i32; 8192];
        let length = unsafe { proc_listallpids(pids.as_mut_ptr().cast(), (pids.len() * 4) as i32) };
        if length <= 0 || length as usize >= pids.len() {
            return Err(
                "unable to bound running Manager discovery; retry after closing Managers".into(),
            );
        }
        if pids.into_iter().take(length as usize).any(|pid| {
            pid != unsafe { libc::getpid() }
                && Some(pid) != allowed_pid
                && executable(pid).is_some_and(|p| p.starts_with(&target))
        }) {
            return Err(
                "a Manager or helper is using the destination application; close it and retry"
                    .into(),
            );
        }
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (target, allowed_pid);
        Err("Manager relocation requires macOS".into())
    }
}
fn plan_parent(plan: &Plan) -> Result<PathBuf> {
    let parent = if plan.online.is_some() {
        plan.target
            .parent()
            .ok_or("Manager parent missing")?
            .to_owned()
    } else {
        parent()?
    };
    if plan.format != 1
        || !identifier(&plan.id)
        || plan.target != parent.join(APP)
        || plan.online.is_some() && !installed_location(&plan.target, &self::parent()?)
        || plan.stage != parent.join(format!(".inkscape-mcp-manager-stage-{}.app", plan.id))
        || plan.backup != parent.join(format!(".inkscape-mcp-manager-backup-{}.app", plan.id))
    {
        return Err("invalid Manager relocation journal".into());
    }
    Ok(parent)
}
// Completed moves keep their preparation record. Only an outstanding stage
// would be orphaned by archiving the installation and its cancellation data.
pub(super) fn pending_preparation(root: &Path) -> Result<bool> {
    Ok(pending_plan(root)?.is_some())
}

fn pending_plan(root: &Path) -> Result<Option<Plan>> {
    let record = root.join("manager-prepared.json");
    if absent(&record) {
        return Ok(None);
    }
    cleanup::regular(&record)?;
    let plan: Plan = json(&record)?;
    plan_parent(&plan)?;
    if plan.retiring.is_some() {
        return Ok(Some(plan));
    }
    match fs::symlink_metadata(&plan.stage) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
        Ok(_) => Ok(Some(plan)),
    }
}

fn pending_message(plan: &Plan) -> String {
    format!(
        "A previous Manager review is still pending. Reopen the same Manager to finish or cancel it before starting another installation. Preparation ID {}.",
        plan.id
    )
}
fn load(root: &Path, name: &str) -> Result<Plan> {
    let plan = checked_plan(root, name)?;
    if plan.retiring.is_some() {
        return Err(
            "Manager cancellation was interrupted. Finish discarding the temporary copy first."
                .into(),
        );
    }
    Ok(plan)
}
fn checked_plan(root: &Path, name: &str) -> Result<Plan> {
    let plan: Plan = json(&root.join(name))?;
    let parent = plan_parent(&plan)?;
    for files in [&plan.after].into_iter().chain(plan.before.as_ref()) {
        if files.len() > 50000
            || files.iter().any(|(name, id)| {
                !managed_relative(name) || !hash(&id.sha256) || id.bytes > 1024 * 1024 * 1024
            })
        {
            return Err("invalid Manager relocation inventory".into());
        }
    }
    destination_parent(&parent)?;
    if let Some(online) = &plan.online {
        online.manifest.validate()?;
        if online.manifest.files != plan.after
            || plan.source != plan.target
            || !matches!(online.channel.as_str(), "stable" | "prerelease")
            || online.profile.iter().any(|(name, path)| {
                !["HOME", "CODEX_HOME", "CFFIXED_USER_HOME"].contains(&name.as_str())
                    || !path.is_absolute()
            })
            || online.bootstrap.len() > 3
        {
            return Err("invalid Manager online plan/profile".into());
        }
        let mut seen = std::collections::BTreeSet::new();
        for (i, c) in online.bootstrap.iter().enumerate() {
            let expected = if c.destination == root.join("bootstrap.json") {
                FileIdentity::of(
                    &serde_json::to_vec_pretty(&online.manifest.bootstrap)
                        .map_err(|e| e.to_string())?,
                )
            } else {
                online.manifest.bootstrap.executable.clone()
            };
            if ![
                "bin/inkscape-mcp",
                "bin/inkscape-mcp-launcher",
                "bootstrap.json",
            ]
            .iter()
            .any(|n| root.join(n) == c.destination)
                || !seen.insert(&c.destination)
                || c.mode & !0o777 != 0
                || c.after != expected
                || installer::optional(&base(root, &plan).join(format!("after-{i}")))?
                    != Some(c.after.clone())
                || c.before.is_some()
                    && installer::optional(&base(root, &plan).join(format!("before-{i}")))?
                        != c.before
            {
                return Err("Manager bootstrap backup differs".into());
            }
        }
        if installer::optional(&base(root, &plan).join("activation-helper"))?
            != Some(online.helper.clone())
        {
            return Err("Manager activation helper changed".into());
        }
        if online.observations.keys().any(|p| {
            !["active.json", "settings.json", "manager-last.json"]
                .iter()
                .any(|name| *p == root.join(name))
        }) {
            return Err("invalid Manager observations".into());
        }
    }
    Ok(plan)
}
fn recover(root: &Path) -> Result<()> {
    if !present(&root.join("manager-journal.json")) {
        return Ok(());
    }
    let plan = load(root, "manager-journal.json")?;
    idle(&plan.target)?;
    recover_plan(root, &plan)
}
fn recover_plan(root: &Path, plan: &Plan) -> Result<()> {
    recover_plan_with(root, plan, |_| Ok(()))
}
fn recover_plan_with(
    root: &Path,
    plan: &Plan,
    mut checkpoint: impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    if !present(&root.join("manager-journal.json")) {
        return Ok(());
    }
    if present(&plan.stage) && inventory(&plan.stage, 1024 * 1024 * 1024)? != plan.after {
        return Err("Manager stage changed after interruption; preserved.".into());
    }
    // Preflight every bootstrap and app location before moving either component.
    // Recovery can itself stop between writes, so accept only the old/new identities.
    if let Some(online) = &plan.online {
        for c in &online.bootstrap {
            let actual = installer::optional(&c.destination)?;
            if actual != c.before && actual != Some(c.after.clone()) {
                return Err("bootstrap changed after interruption; preserved".into());
            }
        }
    }
    if let Some(before) = &plan.before
        && present(&plan.backup)
        && inventory(&plan.backup, 1024 * 1024 * 1024)? != *before
    {
        return Err("Manager backup changed; preserved".into());
    }
    if plan.before.is_some()
        && !present(&plan.backup)
        && (!present(&plan.target)
            || inventory(&plan.target, 1024 * 1024 * 1024)? != *plan.before.as_ref().unwrap())
    {
        return Err("Manager backup is missing; all destinations preserved.".into());
    }
    if present(&plan.target) {
        let actual = inventory(&plan.target, 1024 * 1024 * 1024)?;
        if Some(&actual) == plan.before.as_ref() && !present(&plan.backup) {
            // App already restored; finish any interrupted bootstrap restoration.
        } else {
            if actual != plan.after || present(&plan.stage) {
                return Err(
                    "Manager changed after interruption; preserve it and recover manually".into(),
                );
            }
            #[cfg(target_os = "macos")]
            {
                idle(&plan.target)?;
                idle(&plan.stage)?;
            }
            fs::rename(&plan.target, &plan.stage).map_err(|e| e.to_string())?;
            sync_dir(plan.target.parent().unwrap())?;
            checkpoint("app-unpublish")?;
        }
    }
    if let Some(before) = &plan.before
        && !present(&plan.target)
    {
        if inventory(&plan.backup, 1024 * 1024 * 1024)? != *before {
            return Err("Manager backup changed; preserved".into());
        }
        #[cfg(target_os = "macos")]
        {
            idle(&plan.target)?;
            idle(&plan.backup)?;
        }
        fs::rename(&plan.backup, &plan.target).map_err(|e| e.to_string())?;
        sync_dir(plan.target.parent().unwrap())?;
        checkpoint("app-restore")?;
    }
    if let Some(online) = &plan.online {
        for (i, c) in online.bootstrap.iter().enumerate().rev() {
            if installer::optional(&c.destination)? == c.before {
                continue;
            }
            if let Some(before) = &c.before {
                installer::apply_file(
                    &c.destination,
                    &super::instructions::read(
                        &base(root, plan).join(format!("before-{i}")),
                        before.bytes,
                    )?,
                    c.mode,
                )?;
            } else {
                fs::remove_file(&c.destination).map_err(|e| e.to_string())?;
                sync_dir(c.destination.parent().unwrap())?;
            }
            checkpoint(&format!("bootstrap-restore-{i}"))?;
        }
    }
    // Record the restored outcome before retiring the journal. If this write fails,
    // the journal stays retryable; inspection never announces success while it exists.
    if plan.online.is_some() {
        write_json(
            &root.join("manager-recovery.json"),
            &json!({"state":"recovered","preparation_id":plan.id}),
        )?;
    }
    fs::remove_file(root.join("manager-journal.json")).map_err(|e| e.to_string())?;
    sync_dir(root)
}
fn startup_lock(root: &Path) -> Result<Lock> {
    // Launch Services may start the new Manager before the relocating helper
    // finishes committing. Use the same bounded grace period as MCP startup.
    Lock::acquire_wait(root, std::time::Duration::from_secs(2))
}
pub fn prepare(root: &Path) -> Result<Value> {
    if !cfg!(target_os = "macos") {
        return Err("Manager relocation requires macOS".into());
    }
    let source = current_app()?;
    verify(&source)?;
    let parent = parent()?;
    mkdir(&parent)?;
    mkdir(root)?;
    let _lock = Lock::for_removal(root, std::time::Duration::from_secs(2))?;
    if super::uninstall::interrupted(root)? {
        if !installed_location(&source, &parent) {
            return Err(
                "Open the installed Manager to restore the interrupted connection first.".into(),
            );
        }
        return Ok(installed_status(
            &source,
            &parent,
            Path::new("/Applications"),
        ));
    }
    if let Some(result) = finish_startup(root, &source, &parent)? {
        return Ok(result);
    }
    // The journal may target /Applications even when this distribution would
    // relocate to ~/Applications. Recover under the journal's actual app lock.
    recover_online(root)?;
    let _app_lock = Lock::manager(&parent)?;
    let target = parent.join(APP);
    if installed_location(&source, &parent) {
        let mut status = installed_status(&source, &parent, Path::new("/Applications"));
        // An interrupted review can outlive the release listing or the selected
        // update channel. Offer cancellation before contacting GitHub.
        if let Some(update) = cleanup::pending_update(root, &source) {
            status["pending_manager_update"] = update;
        }
        return Ok(status);
    }
    check_system_copy(&source, &target)?;
    idle(&target)?;
    let before = if target.exists() || target.is_symlink() {
        verify(&target)?;
        let source_team =
            crate::client_management::signature_team(&source).map_err(|e| e.to_string())?;
        let target_team =
            crate::client_management::signature_team(&target).map_err(|e| e.to_string())?;
        if target_team.is_some() && source_team != target_team {
            return Err(
                "Manager signing team differs from the installed application; preserved".into(),
            );
        }
        Some(inventory(&target, 1024 * 1024 * 1024)?)
    } else {
        None
    };
    let after = inventory(&source, 1024 * 1024 * 1024)?;
    if let Some(plan) = pending_plan(root)? {
        return resume_local(root, plan, &source, &target, &before, &after);
    }
    let id = uuid::Uuid::new_v4().to_string();
    let stage = parent.join(format!(".inkscape-mcp-manager-stage-{id}.app"));
    let backup = parent.join(format!(".inkscape-mcp-manager-backup-{id}.app"));
    let staging = cleanup::Scratch::create(&stage, Some(&after))?;
    copy_verified_app(&source, &stage)?;
    if inventory(&stage, 1024 * 1024 * 1024)? != after {
        return Err("Manager changed during relocation.".into());
    }
    let plan = Plan {
        format: 1,
        id: id.clone(),
        source,
        stage: stage.clone(),
        target: target.clone(),
        backup,
        before,
        after,
        retiring: None,
        online: None,
    };
    write_json(&root.join("manager-prepared.json"), &plan)?;
    staging.keep();
    Ok(local_review(&plan))
}
fn local_review(plan: &Plan) -> Value {
    json!({"manager_ready":false,"preparation_id":plan.id,"manager_stage":plan.stage,"manager_application":plan.target,"replaces_existing_manager":plan.before.is_some()})
}
fn resume_local(
    root: &Path,
    mut plan: Plan,
    source: &Path,
    target: &Path,
    before: &Option<BTreeMap<String, FileIdentity>>,
    after: &BTreeMap<String, FileIdentity>,
) -> Result<Value> {
    if plan.online.is_some()
        || plan.target != target
        || [source, &plan.source].iter().any(|path| {
            !path.is_absolute()
                || path.starts_with(target)
                || path.starts_with(&plan.stage)
                || path.starts_with(&plan.backup)
        })
        || !absent(&plan.backup)
    {
        return Err(pending_message(&plan));
    }
    // A different DMG can review a discard, never activate the old copy.
    if plan.retiring.is_some() || &plan.before != before || &plan.after != after {
        return cleanup::discard_review(root, source, &plan)
            .map(|pending| json!({"manager_ready":false,"pending_manager_update":pending}))
            .ok_or_else(|| pending_message(&plan));
    }
    if inventory(&plan.stage, 1024 * 1024 * 1024)? != *after {
        return Err(pending_message(&plan));
    }
    verify(&plan.stage)?;
    idle(&plan.stage)?;
    // The DMG or App Translocation path can change. After verifying both
    // signatures and matching the inventories, rebind only an idle review.
    // A helper holding the old plan will fail its own require_current_plan.
    if plan.source != source {
        idle(&plan.source)?;
    }
    require_current_plan(root, &plan)?;
    if plan.source != source {
        plan.source = source.into();
        write_json(&root.join("manager-prepared.json"), &plan)?;
    }
    Ok(local_review(&plan))
}
#[cfg(any(test, target_os = "macos"))]
fn finish_relocation(
    root: &Path,
    opened: Result<()>,
    rollback: impl FnOnce() -> Result<()>,
) -> Result<()> {
    if let Err(error) = opened {
        // Recovery checks the destination is idle. A failed or timed-out
        // launch may still have started Manager, in which case keep the journal.
        rollback()?;
        return Err(error);
    }
    // After Launch Services accepts the app, never roll it back on a cleanup error.
    fs::remove_file(root.join("manager-journal.json")).map_err(|e| e.to_string())?;
    sync_dir(root)
}
pub fn activate(root: &Path, id: &str, parent_pid: i32) -> Result<Value> {
    #[cfg(target_os = "macos")]
    {
        let plan = load(root, "manager-prepared.json")?;
        if plan.id != id
            || plan.online.is_some()
            || current_app()? != plan.stage
            || parent_pid <= 1
            || parent_pid == unsafe { libc::getpid() }
        {
            return Err("Manager activation context differs".into());
        }
        let deadline = Instant::now() + Duration::from_secs(30);
        while let Some(path) = executable(parent_pid) {
            if path != plan.source.join("Contents/MacOS/inkscape-mcp-manager") {
                return Err("parent Manager identity changed; preserved".into());
            }
            if Instant::now() >= deadline {
                return Err(
                    "parent Manager has not exited; retry relocation after closing it".into(),
                );
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let lock = Lock::acquire(root)?;
        recover_online(root)?;
        let app_lock = Lock::manager(plan.target.parent().unwrap())?;
        require_current_plan(root, &plan)?;
        idle(&plan.target)?;
        if inventory(&plan.stage, 1024 * 1024 * 1024)? != plan.after
            || (if present(&plan.target) {
                Some(inventory(&plan.target, 1024 * 1024 * 1024)?)
            } else {
                None
            }) != plan.before
        {
            return Err("Manager files changed after preparation; preserved".into());
        }
        verify(&plan.stage)?;
        if present(&plan.backup) {
            return Err("Manager backup destination already exists; preserved.".into());
        }
        idle(&plan.target)?;
        idle(&plan.stage)?;
        // A user may have copied the app in Finder while reviewing this install.
        check_system_copy(&plan.stage, &plan.target)?;
        write_json(&root.join("manager-journal.json"), &plan)?;
        let opened = (|| {
            if plan.before.is_some() {
                fs::rename(&plan.target, &plan.backup).map_err(|e| e.to_string())?;
                sync_dir(plan.target.parent().unwrap())?;
            }
            fs::rename(&plan.stage, &plan.target).map_err(|e| e.to_string())?;
            sync_dir(plan.target.parent().unwrap())?;
            verify(&plan.target)?;
            let mut reopen = Command::new("/usr/bin/open");
            reopen.args(["-n", "-a"]).arg(&plan.target);
            // Launch Services does not automatically preserve an isolated/custom
            // profile. Carry only fixed profile paths, never monitoring credentials.
            for name in ["HOME", "CODEX_HOME", "CFFIXED_USER_HOME"] {
                if let Some(value) = std::env::var_os(name) {
                    let path = PathBuf::from(&value);
                    if !path.is_absolute() {
                        return Err("Manager profile path must be absolute".into());
                    }
                    let mut assignment = std::ffi::OsString::from(format!("{name}="));
                    assignment.push(value);
                    reopen.arg("--env").arg(assignment);
                }
            }
            reopen.args(["--args", "-InstallationDirectory"]).arg(root);
            crate::client_management::bounded_output(&mut reopen, 8192)
                .map_err(|e| e.to_string())?;
            Ok(())
        })();
        finish_relocation(root, opened, || recover(root))?;
        // Startup waits on the installation lock, then takes the app lock.
        drop(app_lock);
        drop(lock);
        Ok(json!({"manager_ready":true,"manager_application":plan.target}))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (root, id, parent_pid);
        Err("Manager relocation requires macOS".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dangling_manager_journal_is_not_a_completed_recovery() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let journal = root.join("manager-journal.json");
        std::os::unix::fs::symlink(root.join("missing"), &journal).unwrap();
        assert!(recover_online(&root).is_err());
        assert!(recover(&root).is_err());
        assert!(journal.is_symlink());
    }

    #[cfg(target_os = "macos")]
    pub(super) fn signed_fixture(root: &Path) -> PathBuf {
        let app = root.join("Original.app");
        let executable = app.join("Contents/MacOS/manager");
        let instructions = app.join("Contents/Resources/instructions/initialize.txt");
        mkdir(executable.parent().unwrap()).unwrap();
        mkdir(instructions.parent().unwrap()).unwrap();
        fs::copy("/usr/bin/true", &executable).unwrap();
        let plist = br#"<?xml version="1.0" encoding="UTF-8"?>
    <plist version="1.0"><dict>
    <key>CFBundleIdentifier</key><string>org.inkscape-mcp.manager</string>
    <key>CFBundleExecutable</key><string>manager</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    </dict></plist>"#;
        write(&app.join("Contents/Info.plist"), plist).unwrap();
        write(&instructions, b"sealed instructions").unwrap();
        crate::client_management::bounded_output(
            Command::new("/usr/bin/codesign")
                .args(["--force", "--sign", "-"])
                .arg(&app),
            8192,
        )
        .unwrap();
        app
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn verified_snapshot_rejects_modified_signed_instructions() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let app = signed_fixture(&root);
        let instructions = app.join("Contents/Resources/instructions/initialize.txt");
        let valid = root.join("Verified.app");
        copy_verified_app(&app, &valid).unwrap();
        write(&instructions, b"modified instructions").unwrap();
        let error = copy_verified_app(&app, &root.join("Modified.app")).unwrap_err();
        assert_eq!(error, "Manager signature verification failed");
        assert_eq!(
            fs::read(valid.join("Contents/Resources/instructions/initialize.txt")).unwrap(),
            b"sealed instructions",
        );
    }
    #[test]
    fn installed_status_reports_only_a_distinct_directory_in_the_other_location() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let user = root.join("Home/Applications");
        let system = root.join("Applications");
        let a = user.join(APP);
        let b = system.join(APP);
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        for (source, other) in [(&a, &b), (&b, &a)] {
            let inspect = || installed_status(source, &user, &system);
            let ready = inspect();
            assert_eq!(ready["manager_ready"], true);
            assert_eq!(ready["manager_application"], json!(source));
            assert_eq!(ready["other_manager_application"], json!(other));
            fs::remove_dir(other).unwrap();
            assert!(inspect().get("other_manager_application").is_none());
            std::os::unix::fs::symlink(source, other).unwrap();
            assert!(inspect().get("other_manager_application").is_none());
            fs::remove_file(other).unwrap();
            fs::write(other, b"unrelated").unwrap();
            assert!(inspect().get("other_manager_application").is_none());
            fs::remove_file(other).unwrap();
            fs::create_dir(other).unwrap();
        }
        assert!(
            installed_status(&a, &user, &user)
                .get("other_manager_application")
                .is_none()
        );
    }

    #[test]
    fn manual_relocation_checks_both_applications_folders_without_writing() {
        let temp = tempfile::tempdir().unwrap();
        let system = temp.path().join("Applications");
        let user = temp.path().join("Home/Applications");
        let target = user.join(APP);
        fs::create_dir_all(&user).unwrap();
        fs::create_dir(&system).unwrap();
        check_relocation(&target, &system, |_| unreachable!()).unwrap();
        // Finder installation after preparation must also block activation.
        let app = system.join(APP);
        fs::create_dir(&app).unwrap();
        let message = check_relocation(&target, &system, |path| path == app).unwrap_err();
        assert!(message.contains("Replace"));
        assert!(message.contains(app.to_str().unwrap()));
        assert!(!target.exists());
        let message = check_relocation(&target, &system, |_| false).unwrap_err();
        assert!(!message.contains("Replace"));
        fs::create_dir(&target).unwrap();
        let message = check_relocation(&target, &system, |_| unreachable!()).unwrap_err();
        assert!(message.contains("both"));
        assert!(target.is_dir() && app.is_dir());
        fs::remove_dir(&app).unwrap();
        check_relocation(&target, &system, |_| unreachable!()).unwrap();
    }

    #[test]
    fn relocation_does_not_treat_unsafe_or_unreadable_locations_as_absent() {
        let temp = tempfile::tempdir().unwrap();
        let system = temp.path().join("Applications");
        let target = temp.path().join("Home/Applications").join(APP);
        fs::create_dir(&system).unwrap();
        let app = system.join(APP);
        std::os::unix::fs::symlink(temp.path().join("missing"), &app).unwrap();
        let result = check_relocation(&target, &system, |_| unreachable!());
        assert!(!result.unwrap_err().contains("Replace"));
        assert!(app.is_symlink());
        // A non-directory ancestor fails with ENOTDIR, not ENOENT.
        let file = temp.path().join("file");
        fs::write(&file, "preserve").unwrap();
        assert!(check_relocation(&target, &file, |_| unreachable!()).is_err());
        assert!(!target.exists());
    }

    #[test]
    fn copied_managers_in_both_applications_folders_are_ready_without_relocation() {
        let parent = Path::new("/Users/example/Applications");
        assert!(installed_location(&parent.join(APP), parent));
        assert!(installed_location(
            &Path::new("/Applications").join(APP),
            parent
        ));
        for path in [
            "/Volumes/Inkscape MCP Manager/Inkscape MCP Manager.app",
            "/Users/example/Downloads/Inkscape MCP Manager.app",
            "/Applications/Other.app",
            "/Applications/Subfolder/Inkscape MCP Manager.app",
        ] {
            assert!(!installed_location(Path::new(path), parent));
        }
    }
    fn fixture() -> (tempfile::TempDir, PathBuf, Plan) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let installation = root.join("installation");
        mkdir(&installation).unwrap();
        let target = root.join(APP);
        let stage = root.join("stage.app");
        let backup = root.join("backup.app");
        mkdir(&target).unwrap();
        write(&target.join("payload"), b"old application").unwrap();
        mkdir(&stage).unwrap();
        write(&stage.join("payload"), b"new application").unwrap();
        let before = Some(inventory(&target, 1000).unwrap());
        let after = inventory(&stage, 1000).unwrap();
        let plan = Plan {
            format: 1,
            id: "test".into(),
            source: root.join("source.app"),
            stage,
            target,
            backup,
            before,
            after,
            retiring: None,
            online: None,
        };
        write_json(&installation.join("manager-journal.json"), &plan).unwrap();
        (temp, installation, plan)
    }
    pub(super) fn coordinated_fixture() -> (tempfile::TempDir, PathBuf, Plan) {
        let (temp, root, mut plan) = fixture();
        let base = base(&root, &plan);
        mkdir(&base).unwrap();
        mkdir(&root.join("bin")).unwrap();
        let mut changes = vec![];
        for name in [
            "bin/inkscape-mcp-launcher",
            "bin/inkscape-mcp",
            "bootstrap.json",
        ] {
            write(&root.join(name), b"old bootstrap").unwrap();
            installer::add(
                &root,
                &base,
                &mut changes,
                root.join(name),
                b"new bootstrap",
                name.starts_with("bin/"),
            )
            .unwrap();
        }
        plan.online = Some(Online {
            manifest: release::fixture_manifest(),
            channel: "prerelease".into(),
            profile: profile().unwrap(),
            observations: observations(&root).unwrap(),
            bootstrap: changes,
            helper: FileIdentity::of(b"test helper"),
            baseline_healthy: false,
        });
        write_json(&root.join("manager-journal.json"), &plan).unwrap();
        (temp, root, plan)
    }
    #[test]
    fn reopening_a_recovered_review_marks_the_new_prepared_receipt() {
        let (_temp, root, plan) = coordinated_fixture();
        let path = root.join("manager-outcome.json");
        mark_prepared(&root, &plan).unwrap();
        let original: Value = json(&path).unwrap();
        assert_eq!(original, prepared_receipt(&plan.id, false));
        write_json(
            &root.join("manager-recovery.json"),
            &json!({"state":"recovered","preparation_id":plan.id}),
        )
        .unwrap();
        assert_ne!(original, prepared_receipt(&plan.id, true));
        mark_prepared(&root, &plan).unwrap();
        assert_eq!(
            json::<Value>(&path).unwrap(),
            prepared_receipt(&plan.id, true)
        );
    }
    #[test]
    fn stale_coordinator_cannot_overwrite_another_preparation_or_a_cancellation() {
        let (_temp, root, mut plan) = coordinated_fixture();
        drop(Lock::acquire(&root).unwrap());
        let prepared = root.join("manager-prepared.json");
        let outcome = root.join("manager-outcome.json");
        let original = review_id(&plan).unwrap();
        write_json(&prepared, &plan).unwrap();
        mark_prepared(&root, &plan).unwrap();
        let receipt = fs::read(&outcome).unwrap();
        assert!(activate_online(&root, &original, 0).is_err());
        assert_eq!(fs::read(&outcome).unwrap(), receipt);
        let failure = Err("test restart failed".to_string());
        record_outcome(&root, &original, &failure).unwrap();
        assert_eq!(
            json::<Value>(&outcome).unwrap()["error"],
            "test restart failed"
        );
        plan.id = uuid::Uuid::new_v4().to_string();
        write_json(&prepared, &plan).unwrap();
        mark_prepared(&root, &plan).unwrap();
        let later = fs::read(&outcome).unwrap();
        record_outcome(&root, &original, &failure).unwrap();
        assert_eq!(fs::read(&outcome).unwrap(), later);
        fs::remove_file(prepared).unwrap();
        assert!(record_outcome(&root, &original, &failure).is_err());
        assert_eq!(fs::read(&outcome).unwrap(), later);
    }

    #[test]
    fn saved_update_requires_an_online_commit_bound_to_this_installation() {
        let (_temp, root, mut plan) = coordinated_fixture();
        let previous = FileIdentity::of(b"earlier Manager");
        plan.id = uuid::Uuid::new_v4().to_string();
        plan.target = parent().unwrap().join(APP);
        plan.stage = parent()
            .unwrap()
            .join(format!(".inkscape-mcp-manager-stage-{}.app", plan.id));
        plan.backup = parent()
            .unwrap()
            .join(format!(".inkscape-mcp-manager-backup-{}.app", plan.id));
        plan.source = plan.target.clone();
        plan.before = Some(BTreeMap::from([(
            release::EXECUTABLE.into(),
            previous.clone(),
        )]));
        plan.after = plan.online.as_ref().unwrap().manifest.files.clone();
        let bytes = serde_json::to_vec(&plan).unwrap();
        assert_eq!(
            saved_update(&root, &bytes),
            Some((previous.sha256, "v2.0.0".into()))
        );
        assert!(saved_update(&root.join("other"), &bytes).is_none());
        plan.online.as_mut().unwrap().manifest.publisher = "wrong".into();
        assert!(saved_update(&root, &serde_json::to_vec(&plan).unwrap()).is_none());
        plan.online = None;
        assert!(saved_update(&root, &serde_json::to_vec(&plan).unwrap()).is_none());
    }
    #[test]
    fn restored_outcome_is_durable_before_journal_retirement_and_retryable() {
        let (_temp, root, plan) = coordinated_fixture();
        publish_files(&root, &plan, |_| Ok(())).unwrap();
        fs::create_dir(root.join("manager-recovery.json")).unwrap();
        assert!(recover_plan(&root, &plan).is_err());
        assert!(root.join("manager-journal.json").is_file());
        assert_eq!(
            inventory(&plan.target, 1000).unwrap(),
            *plan.before.as_ref().unwrap()
        );
        fs::remove_dir(root.join("manager-recovery.json")).unwrap();
        recover_plan(&root, &plan).unwrap();
        let outcome: Value = json(&root.join("manager-recovery.json")).unwrap();
        assert_eq!(outcome["state"], "recovered");
        assert_eq!(outcome["preparation_id"], plan.id);
        assert!(!present(&root.join("manager-journal.json")));
        write_json(&root.join("manager-prepared.json"), &plan).unwrap();
        write_json(
            &root.join("manager-outcome.json"),
            &json!({"error":"restart failed"}),
        )
        .unwrap();
        assert!(installer::manager_recovery_complete(&root));
        write_json(
            &root.join("manager-prepared.json"),
            &json!({"id":"later-plan"}),
        )
        .unwrap();
        assert!(!installer::manager_recovery_complete(&root));
        write_json(&root.join("manager-prepared.json"), &plan).unwrap();
        write_json(&root.join("manager-journal.json"), &plan).unwrap();
        assert!(!installer::manager_recovery_complete(&root));
        fs::remove_file(root.join("manager-journal.json")).unwrap();
        let bytes = fs::read(root.join("manager-recovery.json")).unwrap();
        recover_plan(&root, &plan).unwrap();
        assert_eq!(fs::read(root.join("manager-recovery.json")).unwrap(), bytes);
        // A retry can reuse the same reviewed preparation. Its successful commit
        // supersedes the earlier receipt even though both carry the same UUID.
        write_json(&root.join("manager-journal.json"), &plan).unwrap();
        publish_files(&root, &plan, |_| Ok(())).unwrap();
        commit_manager_journal(&root).unwrap();
        assert!(!installer::manager_recovery_complete(&root));
    }
    #[test]
    fn coordinated_app_bootstrap_publication_and_recovery_boundaries_are_idempotent() {
        for boundary in [
            "app-backup",
            "app-publish",
            "bootstrap-0",
            "bootstrap-1",
            "bootstrap-2",
        ] {
            let (_temp, root, plan) = coordinated_fixture();
            assert!(
                publish_files(&root, &plan, |at| if at == boundary {
                    Err("interrupted".into())
                } else {
                    Ok(())
                })
                .is_err()
            );
            recover_plan(&root, &plan).unwrap();
            recover_plan(&root, &plan).unwrap();
            assert_eq!(
                inventory(&plan.target, 1000).unwrap(),
                *plan.before.as_ref().unwrap()
            );
            for c in &plan.online.as_ref().unwrap().bootstrap {
                assert_eq!(installer::optional(&c.destination).unwrap(), c.before);
            }
            assert_eq!(inventory(&plan.stage, 1000).unwrap(), plan.after);
        }
        for boundary in [
            "app-unpublish",
            "app-restore",
            "bootstrap-restore-2",
            "bootstrap-restore-1",
            "bootstrap-restore-0",
        ] {
            let (_temp, root, plan) = coordinated_fixture();
            publish_files(&root, &plan, |_| Ok(())).unwrap();
            assert!(
                recover_plan_with(&root, &plan, |at| if at == boundary {
                    Err("recovery interrupted".into())
                } else {
                    Ok(())
                })
                .is_err()
            );
            recover_plan(&root, &plan).unwrap();
            recover_plan(&root, &plan).unwrap();
            assert_eq!(
                inventory(&plan.target, 1000).unwrap(),
                *plan.before.as_ref().unwrap()
            );
            for c in &plan.online.as_ref().unwrap().bootstrap {
                assert_eq!(installer::optional(&c.destination).unwrap(), c.before);
            }
        }
    }
    #[test]
    fn coordinated_crash_child() {
        let Some(root) = std::env::var_os("INKSCAPE_MCP_TEST_MANAGER_CRASH_ROOT") else {
            return;
        };
        let root = PathBuf::from(root);
        assert_eq!(
            super::super::instructions::read(&root.join("owned-crash-fixture"), 100).unwrap(),
            b"owned Manager self-update test"
        );
        let plan: Plan = json(&root.join("manager-journal.json")).unwrap();
        let _lock = Lock::acquire(&root).unwrap();
        let _app_lock = Lock::manager(plan.target.parent().unwrap()).unwrap();
        let boundary = std::env::var("INKSCAPE_MCP_TEST_MANAGER_CRASH_BOUNDARY").unwrap();
        let crash = |at: &str| {
            if at == boundary {
                std::process::exit(91);
            }
            Ok(())
        };
        if std::env::var("INKSCAPE_MCP_TEST_MANAGER_CRASH_ACTION").unwrap() == "publish" {
            publish_files(&root, &plan, crash).unwrap();
        } else {
            recover_plan_with(&root, &plan, crash).unwrap();
        }
        panic!("requested crash boundary was not reached");
    }
    #[test]
    fn abrupt_process_exit_releases_locks_and_recovers_each_app_bootstrap_boundary() {
        for (action, boundaries) in [
            (
                "publish",
                vec![
                    "app-backup",
                    "app-publish",
                    "bootstrap-0",
                    "bootstrap-1",
                    "bootstrap-2",
                ],
            ),
            (
                "recover",
                vec![
                    "app-unpublish",
                    "app-restore",
                    "bootstrap-restore-2",
                    "bootstrap-restore-1",
                    "bootstrap-restore-0",
                ],
            ),
        ] {
            for boundary in boundaries {
                let (_temp, root, plan) = coordinated_fixture();
                write(
                    &root.join("owned-crash-fixture"),
                    b"owned Manager self-update test",
                )
                .unwrap();
                if action == "recover" {
                    publish_files(&root, &plan, |_| Ok(())).unwrap();
                }
                let mut child = Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "update::manager_app::tests::coordinated_crash_child",
                    ])
                    .env("INKSCAPE_MCP_TEST_MANAGER_CRASH_ROOT", &root)
                    .env("INKSCAPE_MCP_TEST_MANAGER_CRASH_BOUNDARY", boundary)
                    .env("INKSCAPE_MCP_TEST_MANAGER_CRASH_ACTION", action)
                    .stdout(std::process::Stdio::null())
                    .spawn()
                    .unwrap();
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
                let status = loop {
                    if let Some(status) = child.try_wait().unwrap() {
                        break status;
                    }
                    if std::time::Instant::now() >= deadline {
                        child.kill().unwrap();
                        child.wait().unwrap();
                        panic!("owned crash fixture exceeded deadline");
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                };
                assert_eq!(status.code(), Some(91), "{action}/{boundary}");
                let _lock = Lock::acquire(&root).unwrap();
                let _app_lock = Lock::manager(plan.target.parent().unwrap()).unwrap();
                recover_plan(&root, &plan).unwrap();
                recover_plan(&root, &plan).unwrap();
                assert_eq!(
                    inventory(&plan.target, 1000).unwrap(),
                    *plan.before.as_ref().unwrap()
                );
                assert_eq!(inventory(&plan.stage, 1000).unwrap(), plan.after);
                for c in &plan.online.as_ref().unwrap().bootstrap {
                    assert_eq!(installer::optional(&c.destination).unwrap(), c.before);
                }
            }
        }
    }
    #[test]
    fn coordinated_recovery_preflights_every_location_and_preserves_later_changes() {
        for changed in ["app", "backup", "bootstrap", "missing-backup"] {
            let (_temp, root, plan) = coordinated_fixture();
            publish_files(&root, &plan, |_| Ok(())).unwrap();
            match changed {
                "app" => write(&plan.target.join("payload"), b"user change").unwrap(),
                "backup" => write(&plan.backup.join("payload"), b"user change").unwrap(),
                "bootstrap" => write(&root.join("bin/inkscape-mcp"), b"later bootstrap").unwrap(),
                _ => fs::remove_dir_all(&plan.backup).unwrap(),
            }
            let before = inventory(root.parent().unwrap(), 1024 * 1024).unwrap();
            assert!(recover_plan(&root, &plan).is_err());
            assert_eq!(
                inventory(root.parent().unwrap(), 1024 * 1024).unwrap(),
                before
            );
        }
    }
    #[test]
    fn manager_review_pins_metadata_selection_bootstrap_and_complete_destination() {
        for changed in [
            "manifest",
            "settings",
            "active",
            "history",
            "bootstrap",
            "app",
        ] {
            let (_temp, root, mut plan) = coordinated_fixture();
            let review = FileIdentity::of(&serde_json::to_vec(&plan).unwrap()).sha256;
            match changed {
                "manifest" => plan.online.as_mut().unwrap().manifest.tag = "v99.0.0".into(),
                "settings" | "active" => {
                    write(&root.join(format!("{changed}.json")), b"later selection").unwrap()
                }
                "bootstrap" => write(&root.join("bin/inkscape-mcp"), b"later bootstrap").unwrap(),
                "history" => {
                    write(&root.join("manager-last.json"), b"foreign later history").unwrap()
                }
                _ => write(&plan.target.join("payload"), b"later app").unwrap(),
            }
            assert!(verify_prepared(&root, &plan, &review).is_err());
        }
    }
    #[test]
    fn publication_preserves_a_backup_directory_created_after_review() {
        let (_temp, root, plan) = coordinated_fixture();
        mkdir(&plan.backup).unwrap();
        let before = inventory(root.parent().unwrap(), 1024 * 1024).unwrap();
        assert!(publish_files(&root, &plan, |_| Ok(())).is_err());
        assert_eq!(
            inventory(root.parent().unwrap(), 1024 * 1024).unwrap(),
            before
        );
    }
    #[test]
    fn target_bootstrap_refuses_incompatible_retained_components_without_settings_or_mutation() {
        use super::super::install::{Pair, Selector};
        let (_temp, root, _plan) = fixture();
        let manifest = release::fixture_manifest();
        let pair = Pair {
            tag: "v1.0.0".into(),
            runtime: RuntimeManifest {
                format: 1,
                distribution_tag: "v1.0.0".into(),
                build_id: "retained".into(),
                source_revision: "old".into(),
                os: "macos".into(),
                architecture: "aarch64".into(),
                minimum_os_major: 15,
                text_interface: TEXT_INTERFACE,
                helper_protocol: HELPER_PROTOCOL,
                launcher_minimum: 1,
                asset: manifest.asset.clone(),
            },
            instructions: super::super::instructions::manifest(
                "old",
                &super::super::instructions::default_files(),
            ),
        };
        let selected = Selector {
            format: 1,
            channel: "stable".into(),
            current: pair.clone(),
            previous: Some(pair),
        };
        write_json(&root.join("active.json"), &selected).unwrap();
        let before = inventory(&root, 1024 * 1024).unwrap();
        preserves_selection(&root, &manifest).unwrap();
        for field in [
            "format", "selector", "text", "helper", "launcher", "previous",
        ] {
            let mut incompatible = manifest.clone();
            let mut selection = selected.clone();
            match field {
                "format" => incompatible.component_format += 1,
                "selector" => selection.format += 1,
                "text" => incompatible.text_interface += 1,
                "helper" => incompatible.helper_protocol += 1,
                "launcher" => incompatible.launcher_version = 0,
                _ => selection.previous.as_mut().unwrap().runtime.helper_protocol += 1,
            };
            write_json(&root.join("active.json"), &selection).unwrap();
            let snapshot = inventory(&root, 1024 * 1024).unwrap();
            assert!(preserves_selection(&root, &incompatible).is_err());
            assert_eq!(inventory(&root, 1024 * 1024).unwrap(), snapshot);
        }
        write_json(&root.join("active.json"), &selected).unwrap();
        assert_eq!(inventory(&root, 1024 * 1024).unwrap(), before);
        assert!(!root.join("settings.json").exists());
        let settings = super::super::install::Settings {
            format: FORMAT,
            legacy_skill_owner: root.clone(),
            skills: vec![],
            environment: BTreeMap::from([
                (
                    "INKSCAPE_MCP_WORKSPACE_ROOTS".into(),
                    root.display().to_string(),
                ),
                ("PATH".into(), "/usr/bin:/bin".into()),
                ("INKSCAPE_MCP_LIVE_ENABLED".into(), "false".into()),
                ("INKSCAPE_MCP_ENGINE_MODE".into(), "per_call".into()),
            ]),
        };
        write_json(&root.join("settings.json"), &settings).unwrap();
        for field in ["launcher", "helper"] {
            let mut future = selected.clone();
            future.previous = None;
            let mut target = manifest.clone();
            if field == "launcher" {
                future.current.runtime.launcher_minimum = LAUNCHER_VERSION + 1;
                target.launcher_version = LAUNCHER_VERSION + 1;
            } else {
                future.current.runtime.helper_protocol = HELPER_PROTOCOL + 1;
                target.helper_protocol = HELPER_PROTOCOL + 1;
            }
            write_json(&root.join("active.json"), &future).unwrap();
            preserves_selection(&root, &target).unwrap();
            assert!(!actor_supports(&future.current));
            // No runtime files exist; an attempted old-actor probe would fail.
            probe_with_current_actor(&root).unwrap();
        }
        fs::remove_file(root.join("active.json")).unwrap();
        write_json(
            &root.join("settings.json"),
            &json!({"format":FORMAT,"preserved":"synthetic private setting"}),
        )
        .unwrap();
        let saved = inventory(&root, 1024 * 1024).unwrap();
        let mut target = manifest;
        target.component_format += 1;
        assert!(preserves_selection(&root, &target).is_err());
        assert_eq!(inventory(&root, 1024 * 1024).unwrap(), saved);
    }
    #[cfg(unix)]
    #[test]
    fn complete_stage_sync_refuses_links_without_following_them() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        mkdir(&root.join("Contents/Resources/empty")).unwrap();
        write(&root.join("Contents/Resources/file"), b"sealed bytes").unwrap();
        sync_stage(&root).unwrap();
        std::os::unix::fs::symlink("missing", root.join("Contents/link")).unwrap();
        assert!(sync_stage(&root).is_err());
        assert!(root.join("Contents/link").is_symlink());
    }
    #[test]
    fn startup_ack_requires_atomic_matching_commit_not_offline_rollback() {
        let (_temp, root, plan) = coordinated_fixture();
        let review = FileIdentity::of(&serde_json::to_vec(&plan).unwrap()).sha256;
        publish_files(&root, &plan, |_| Ok(())).unwrap();
        assert!(!acknowledged(&root, &review));
        commit_manager_journal(&root).unwrap();
        assert!(!present(&root.join("manager-journal.json")));
        assert!(acknowledged(&root, &review));
        assert!(!recover_online(&root).unwrap());
        assert_eq!(inventory(&plan.target, 1000).unwrap(), plan.after);
        for c in &plan.online.as_ref().unwrap().bootstrap {
            assert_eq!(
                installer::optional(&c.destination).unwrap(),
                Some(c.after.clone())
            );
        }
        let (_temp, root, plan) = coordinated_fixture();
        let review = FileIdentity::of(&serde_json::to_vec(&plan).unwrap()).sha256;
        publish_files(&root, &plan, |_| Ok(())).unwrap();
        recover_plan(&root, &plan).unwrap();
        assert!(!present(&root.join("manager-journal.json")));
        assert!(!acknowledged(&root, &review));
    }
    #[test]
    fn fast_reopen_waits_for_relocation_commit_before_inspecting_the_journal() {
        let (_temp, root, plan) = fixture();
        let parent = plan.target.parent().unwrap();
        let installation = Lock::acquire(&root).unwrap();
        let app = Lock::manager(parent).unwrap();
        assert!(Lock::acquire(&root).is_err());
        std::thread::scope(|scope| {
            let path = root.as_path();
            scope.spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(75));
                finish_relocation(path, Ok(()), || unreachable!()).unwrap();
                drop(app);
                drop(installation);
            });
            let _installation = startup_lock(&root).unwrap();
            let _app = Lock::manager(parent).unwrap();
            assert!(!present(&root.join("manager-journal.json")));
        });
    }

    #[test]
    fn destination_lock_serializes_managers_using_different_installations() {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().canonicalize().unwrap();
        let lock = Lock::manager(&parent).unwrap();
        assert!(Lock::manager(&parent).is_err());
        drop(lock);
        Lock::manager(&parent).unwrap();
    }
    #[cfg(unix)]
    #[test]
    fn recovery_preserves_later_dangling_target_stage_and_backup_links() {
        for slot in ["target", "stage", "backup"] {
            let (_temp, root, plan) = coordinated_fixture();
            publish_files(&root, &plan, |_| Ok(())).unwrap();
            let path = match slot {
                "target" => &plan.target,
                "stage" => &plan.stage,
                _ => &plan.backup,
            };
            if path.exists() {
                fs::rename(path, root.join("user-preserved.app")).unwrap();
            }
            std::os::unix::fs::symlink("later-user-dangling-link", path).unwrap();
            let before = plan
                .online
                .as_ref()
                .unwrap()
                .bootstrap
                .iter()
                .map(|c| installer::optional(&c.destination).unwrap())
                .collect::<Vec<_>>();
            assert!(recover_plan(&root, &plan).is_err());
            assert_eq!(
                fs::read_link(path).unwrap(),
                Path::new("later-user-dangling-link")
            );
            assert_eq!(
                plan.online
                    .as_ref()
                    .unwrap()
                    .bootstrap
                    .iter()
                    .map(|c| installer::optional(&c.destination).unwrap())
                    .collect::<Vec<_>>(),
                before
            );
            assert!(present(&root.join("manager-journal.json")));
        }
    }
    #[test]
    #[cfg(target_os = "macos")]
    fn parent_process_path_matches_canonical_translocation_and_volume_paths() {
        let suffix = Path::new("folders/test/AppTranslocation/uuid/d")
            .join(APP)
            .join(release::EXECUTABLE);
        assert_eq!(
            process_path(&Path::new("/var").join(&suffix)),
            Path::new("/private/var").join(&suffix)
        );
        let mounted = Path::new("/Volumes/Inkscape MCP Manager 1")
            .join(APP)
            .join(release::EXECUTABLE);
        assert_eq!(process_path(&mounted), mounted);
    }

    #[test]
    fn failed_reopen_restores_an_idle_manager_or_an_empty_destination() {
        for replacing in [true, false] {
            let (_temp, root, mut plan) = fixture();
            let journal = root.join("manager-journal.json");
            if replacing {
                fs::rename(&plan.target, &plan.backup).unwrap();
            } else {
                fs::remove_file(plan.target.join("payload")).unwrap();
                fs::remove_dir(&plan.target).unwrap();
                plan.before = None;
                write_json(&journal, &plan).unwrap();
            }
            fs::rename(&plan.stage, &plan.target).unwrap();
            let result = finish_relocation(&root, Err("open failed".into()), || {
                recover_plan(&root, &plan)
            });
            assert_eq!(result.unwrap_err(), "open failed");
            assert!(!present(&journal));
            assert_eq!(inventory(&plan.stage, 1000).unwrap(), plan.after);
            assert_eq!(present(&plan.target), replacing);
            if replacing {
                assert_eq!(inventory(&plan.target, 1000).unwrap(), plan.before.unwrap());
            }
        }
    }

    #[test]
    fn busy_relocation_can_be_acknowledged_by_the_published_manager() {
        let (_temp, root, plan) = fixture();
        let journal = root.join("manager-journal.json");
        write_json(&root.join("manager-prepared.json"), &plan).unwrap();
        fs::rename(&plan.target, &plan.backup).unwrap();
        fs::rename(&plan.stage, &plan.target).unwrap();
        let result = finish_relocation(&root, Err("open timed out".into()), || {
            Err("destination busy".into())
        });
        assert_eq!(result.unwrap_err(), "destination busy");
        assert!(present(&journal));
        acknowledge_relocation(&root, &plan).unwrap();
        assert_eq!(inventory(&plan.target, 1000).unwrap(), plan.after);
        assert_eq!(inventory(&plan.backup, 1000).unwrap(), plan.before.unwrap());
        assert!(!present(&journal));
    }

    #[test]
    fn fresh_relocation_requires_an_absent_backup_before_acknowledgment() {
        let (_temp, root, mut plan) = fixture();
        plan.before = None;
        fs::rename(&plan.target, &plan.backup).unwrap();
        fs::rename(&plan.stage, &plan.target).unwrap();
        let journal = root.join("manager-journal.json");
        write_json(&journal, &plan).unwrap();
        write_json(&root.join("manager-prepared.json"), &plan).unwrap();
        assert!(acknowledge_relocation(&root, &plan).is_err());
        assert!(present(&journal));
        fs::rename(&plan.backup, root.join("unrelated")).unwrap();
        acknowledge_relocation(&root, &plan).unwrap();
        assert_eq!(inventory(&plan.target, 1000).unwrap(), plan.after);
        assert!(!present(&journal));
    }

    #[test]
    fn relocation_acknowledgment_preserves_conflicting_state() {
        for change in [
            "target",
            "backup",
            "missing backup",
            "stage",
            "journal",
            "prepared",
            "source",
        ] {
            let (_temp, root, mut plan) = fixture();
            let journal = root.join("manager-journal.json");
            let prepared = root.join("manager-prepared.json");
            fs::rename(&plan.target, &plan.backup).unwrap();
            fs::rename(&plan.stage, &plan.target).unwrap();
            if change == "source" {
                plan.source = plan.target.clone();
            }
            write_json(&journal, &plan).unwrap();
            write_json(&prepared, &plan).unwrap();
            match change {
                "target" => write(&plan.target.join("payload"), b"changed").unwrap(),
                "backup" => write(&plan.backup.join("payload"), b"changed").unwrap(),
                "missing backup" => fs::rename(&plan.backup, root.join("elsewhere")).unwrap(),
                "stage" => std::os::unix::fs::symlink(root.join("missing"), &plan.stage).unwrap(),
                "journal" => write(&journal, b"changed").unwrap(),
                "prepared" => write(&prepared, b"changed").unwrap(),
                _ => {}
            }
            let state = || {
                (
                    inventory(&root, 65536).unwrap(),
                    inventory(&plan.target, 65536).unwrap(),
                    inventory(&plan.backup, 65536).ok(),
                    fs::read_link(&plan.stage).ok(),
                )
            };
            let before = state();
            assert!(acknowledge_relocation(&root, &plan).is_err(), "{change}");
            assert_eq!(state(), before, "{change}");
        }
    }

    #[test]
    fn every_manager_move_boundary_restores_old_application_and_retains_new_candidate() {
        for boundary in 0..=2 {
            let (_temp, root, plan) = fixture();
            if boundary >= 1 {
                fs::rename(&plan.target, &plan.backup).unwrap();
            }
            if boundary >= 2 {
                fs::rename(&plan.stage, &plan.target).unwrap();
            }
            recover_plan(&root, &plan).unwrap();
            assert_eq!(inventory(&plan.target, 1000).unwrap(), plan.before.unwrap());
            assert_eq!(inventory(&plan.stage, 1000).unwrap(), plan.after);
            assert!(!present(&root.join("manager-journal.json")));
        }
    }
    #[test]
    fn changed_manager_backup_or_destination_is_preserved_before_any_move() {
        for damage in ["backup", "target"] {
            let (_temp, root, plan) = fixture();
            fs::rename(&plan.target, &plan.backup).unwrap();
            fs::rename(&plan.stage, &plan.target).unwrap();
            let changed = if damage == "backup" {
                &plan.backup
            } else {
                &plan.target
            };
            write(&changed.join("payload"), b"later edit").unwrap();
            let before_target = inventory(&plan.target, 1000).unwrap();
            let before_backup = inventory(&plan.backup, 1000).unwrap();
            assert!(recover_plan(&root, &plan).is_err());
            assert_eq!(inventory(&plan.target, 1000).unwrap(), before_target);
            assert_eq!(inventory(&plan.backup, 1000).unwrap(), before_backup);
            assert!(!present(&plan.stage));
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
#[path = "manager_app_native_tests.rs"]
mod native_tests;
