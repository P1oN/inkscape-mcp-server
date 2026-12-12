//! Read-only checks for the permanent installation. A known top-level name
//! alone does not prove ownership of a launcher, Runtime, or instruction set.
use super::super::{
    install::{self, Settings},
    instructions::{Instructions, guarded},
    manifests::{FileIdentity, Result, hash, identifier},
    storage,
};
use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

pub(super) fn idle(root: &Path) -> Result<()> {
    const BUSY: &str = "Close active Inkscape MCP connections and try again. The installation is still in use or running processes could not be checked.";
    #[cfg(target_os = "macos")]
    super::super::manager_app::idle(root).map_err(|_| BUSY.to_string())?;
    #[cfg(target_os = "linux")]
    for process in fs::read_dir("/proc").map_err(|_| BUSY)? {
        let process = process.map_err(|_| BUSY)?;
        if let Ok(pid) = process.file_name().to_string_lossy().parse::<u32>()
            && pid != std::process::id()
            && fs::read_link(process.path().join("exe")).is_ok_and(|exe| exe.starts_with(root))
        {
            return Err(BUSY.into());
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    return Err(BUSY.into());
    Ok(())
}

pub(super) fn metadata(path: &Path) -> Result<fs::Metadata> {
    guarded(path)?;
    let m = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !(m.is_dir() || m.is_file() && m.nlink() == 1) {
        return Err("Refusing to move a linked or special file.".into());
    }
    Ok(m)
}

pub(super) fn check_lock(root: &Path) -> Result<()> {
    if root.to_str().is_none() || root.canonicalize().as_deref().ok() != Some(root) {
        return Err("Review the installation using its original, absolute location.".into());
    }
    // Lock::acquire normally creates the lock. Never create one for an unknown
    // destination or a stale review of an already removed installation.
    let lock = metadata(&root.join("update.lock"))?;
    if !lock.is_file() || lock.len() != 0 || lock.mode() & 0o077 != 0 {
        return Err("Invalid installation lock.".into());
    }
    Ok(())
}

fn backup_item(parts: &[&str], directory: bool) -> bool {
    let [name, children @ ..] = parts else {
        return directory;
    };
    let tree = directory || !children.is_empty();
    match *name {
        // Older Manager updates kept their unpacked distribution in the backup.
        "inkscape-mcp-launcher" => tree,
        "activation-helper"
        | "download.tar.gz"
        | "instruction-releases.json"
        | "selector-before.json"
        | "selector-after.json" => !tree,
        _ => name.rsplit_once('-').is_some_and(|(prefix, index)| {
            let Ok(index) = index.parse::<u8>() else {
                return false;
            };
            match prefix {
                "before" | "after" => index < 32 && !tree,
                "incoming" | "local-input" | "baseline-input" => index < 2 && !tree,
                "new" | "old" | "interrupted" | "skill-original" => index < 2 && tree,
                _ => false,
            }
        }),
    }
}

fn allowed(name: &str, directory: bool) -> bool {
    let parts: Vec<_> = name.split('/').collect();
    match parts.as_slice() {
        [
            "active.json"
            | "settings.json"
            | "bootstrap.json"
            | "update.lock"
            | "installation-last.json"
            | "installation-prepared.json"
            | "manager-last.json"
            | "manager-outcome.json"
            | "manager-prepared.json"
            | "manager-recovery.json",
        ] => !directory,
        [
            "bin"
            | "runtime"
            | "instructions"
            | "staging"
            | "history"
            | "backups"
            | "runtime-verification",
        ] => directory,
        ["bin", "inkscape-mcp" | "inkscape-mcp-launcher"] => !directory,
        ["history", record] => !directory && record.strip_suffix(".json").is_some_and(hash),
        ["runtime-verification", build] => directory && identifier(build),
        ["runtime-verification", build, receipt] => {
            !directory && identifier(build) && receipt.strip_suffix(".json").is_some_and(hash)
        }
        ["backups", "legacy-configuration"] => directory,
        [
            "backups",
            "legacy-configuration",
            "clients.json" | "setup.conf" | "sentry.conf",
        ] => !directory,
        ["backups", id, rest @ ..] => {
            uuid::Uuid::parse_str(id).is_ok() && backup_item(rest, directory)
        }
        ["runtime", _, ".inkscape-mcp-local", ..] => false,
        ["runtime", build, rest @ ..] => identifier(build) && (directory || !rest.is_empty()),
        ["instructions", id, rest @ ..] => {
            id.split('-').next().is_some_and(hash) && (directory || !rest.is_empty())
        }
        ["staging", "initial-instructions", rest @ ..] => directory || !rest.is_empty(),
        _ => false,
    }
}

// Compare every retained item, including empty directories. mtime/ctime and
// inode distinguish replacement or edits in history and archived versions.
// Read-only probes and launches may change access times, which are excluded.
pub(super) fn stamp(root: &Path) -> Result<FileIdentity> {
    let device = metadata(root.parent().ok_or("Missing installation parent.")?)?.dev();
    let mut pending = vec![root.to_owned()];
    let mut entries = BTreeMap::new();
    while let Some(path) = pending.pop() {
        let relative = path.strip_prefix(root).unwrap();
        let name = relative.to_str().ok_or("Invalid installation path.")?;
        let m = metadata(&path)?;
        // The journal is created after review. Its contents are verified
        // separately. Ignore only this file and the root directory timestamps
        // changed by its publication, never the root inode or child entries.
        if name == super::recovery::JOURNAL && m.is_file() {
            continue;
        }
        if m.dev() != device
            || !name.is_empty() && (!storage::managed_relative(name) || !allowed(name, m.is_dir()))
        {
            return Err(format!(
                "Unexpected installation item {name}. Keep it safe and review the installation before removing it."
            ));
        }
        if m.is_dir() {
            for entry in fs::read_dir(&path).map_err(|e| e.to_string())? {
                if entries.len() + pending.len() >= 50_000 {
                    return Err("Installation exceeds the removal review limit.".into());
                }
                pending.push(entry.map_err(|e| e.to_string())?.path());
            }
        }
        entries.insert(
            name.to_owned(),
            (
                m.dev(),
                m.ino(),
                m.mode(),
                (!name.is_empty()).then(|| {
                    (
                        m.len(),
                        m.mtime(),
                        m.mtime_nsec(),
                        m.ctime(),
                        m.ctime_nsec(),
                    )
                }),
            ),
        );
    }
    Ok(FileIdentity::of(
        &serde_json::to_vec(&entries).map_err(|e| e.to_string())?,
    ))
}

fn directories(dir: &Path) -> Result<Vec<PathBuf>> {
    fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .map(|entry| entry.map(|e| e.path()).map_err(|e| e.to_string()))
        .collect()
}

pub(super) fn installation(root: &Path) -> Result<(Settings, String)> {
    if super::super::manager_app::pending_preparation(root)? {
        return Err(
            "Finish or cancel the pending Manager update before removing this installation.".into(),
        );
    }
    let settings: Settings = storage::json(&root.join("settings.json"))?;
    settings.validate()?;
    let overlaps = |p: &Path| root.starts_with(p) || p.starts_with(root);
    if settings.legacy_skill_owner != root && overlaps(&settings.legacy_skill_owner)
        || settings.skills.iter().any(|p| overlaps(p))
        || std::env::split_paths(&settings.environment["INKSCAPE_MCP_WORKSPACE_ROOTS"]).any(|p| {
            !p.is_absolute() || overlaps(&p) || p.canonicalize().is_ok_and(|p| overlaps(&p))
        })
    {
        return Err("Installation overlaps a drawing workspace, skill or source folder.".into());
    }
    let active = install::selector(root)?;
    if !install::installation_report(root, &active)["launcher_build"].is_string() {
        return Err("Permanent launcher identity could not be verified. Repair the installation before removing it.".into());
    }
    install::validate_pair(root, &active.current)?;
    // Retained releases must still be managed bundles, not arbitrary folders
    // someone placed beside the selected version.
    let current = install::runtime_path(root, &active.current)?;
    for path in directories(&root.join("runtime"))? {
        if path != current {
            let expected: BTreeMap<String, FileIdentity> = storage::json(&path.join("FILES.json"))?;
            let mut actual = storage::inventory(&path, 1024 * 1024 * 1024)?;
            actual.remove("FILES.json");
            let library = crate::runtime_layout::library(&path);
            let metadata: serde_json::Value = storage::json(&library.join("package.json"))?;
            if actual != expected
                || metadata["build_info"]["build_id"].as_str()
                    != path.file_name().and_then(|s| s.to_str())
            {
                return Err("Retained runtime contains unrecognized files.".into());
            }
        }
    }
    for path in directories(&root.join("instructions"))? {
        let bundle = Instructions::load(&path)?;
        if !path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(&bundle.manifest.content_id)
        {
            return Err("Unrecognized instruction bundle.".into());
        }
    }
    let initial = root.join("staging/initial-instructions");
    if initial.exists() {
        Instructions::load(&initial)?;
    }
    Ok((settings, active.current.runtime.build_id))
}
