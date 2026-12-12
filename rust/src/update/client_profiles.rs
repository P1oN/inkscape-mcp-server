//! A veto on removal, never authority to read or edit a different client's files.
//! The last user-settings save and the last component rollback are independent.
//! Neither journal by itself enumerates all prior registrations.
use super::{manifests::Result, storage};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
};

const RECORD: &str = "backups/legacy-configuration/client-profiles.json";
const INVALID: &str = "Cannot verify the saved client profiles. Preserve this installation and inspect its client registrations.";

#[derive(Debug, PartialEq, Eq, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Status {
    Registered,
    Disconnected,
}

type Profiles = BTreeMap<PathBuf, Status>;

pub(super) fn recorded(root: &Path) -> Result<Profiles> {
    let path = root.join(RECORD);
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Profiles::new()),
        Ok(meta) if meta.is_file() => {}
        _ => return Err(INVALID.into()),
    }
    let profiles: Profiles = storage::json(&path).map_err(|_| INVALID)?;
    validate(&profiles)?;
    Ok(profiles)
}

fn validate(profiles: &Profiles) -> Result<()> {
    if profiles.len() > 64
        || profiles.keys().any(|p| {
            !p.is_absolute()
                || p.components().any(|c| c == Component::ParentDir)
                || !matches!(
                    p.file_name().and_then(|n| n.to_str()),
                    Some("config.toml" | ".claude.json")
                )
        })
    {
        return Err(INVALID.into());
    }
    Ok(())
}

fn save(root: &Path, profiles: &Profiles) -> Result<()> {
    validate(profiles)?;
    storage::write_json(&root.join(RECORD), profiles)
}

// Called under update.lock after the client changes and before the activation
// journal is retired. A crash can leave an extra veto but cannot lose a binding.
// Keep the recovery journal readable by the previously installed launcher.
pub(super) fn remember<'a>(root: &Path, configs: impl Iterator<Item = &'a PathBuf>) -> Result<()> {
    let mut configs = configs.peekable();
    if configs.peek().is_none() {
        return Ok(());
    }
    let mut profiles = recorded(root)?;
    let mut changed = false;
    for config in configs {
        changed |= profiles.insert(config.clone(), Status::Registered) != Some(Status::Registered);
    }
    if changed {
        save(root, &profiles)?;
    }
    Ok(())
}

pub(super) fn detached(root: &Path, config: &Path) -> Result<()> {
    let mut profiles = recorded(root)?;
    // Older launchers saved only the wizard plan. The disconnect command
    // verified this exact current profile even if the registry predates it.
    if profiles.get(config) != Some(&Status::Disconnected) {
        profiles.insert(config.to_owned(), Status::Disconnected);
        save(root, &profiles)?;
    }
    Ok(())
}
