//! Review and detach a verified installation without deleting files or
//! launching client tools. The private sibling archive records the original
//! locations and contents before touching either profile.
mod clients;
mod recovery;
mod state;
#[cfg(test)]
mod tests;

use super::{
    install::Settings,
    instructions::{guarded, read},
    manifests::{FileIdentity, Result, hash},
    storage::{self, Lock, sync_dir},
};
use clients::Clients;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
};

const CLIENT_LIMIT: u64 = 4 * 1024 * 1024;
const STALE: &str = "The installation, client settings or skills changed. Review removal again.";

struct Removal {
    summary: Value,
    archive: PathBuf,
    manifest: Value,
    stamp: FileIdentity,
    settings: Settings,
    clients: Clients,
    originals: Vec<Profile>,
}

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    mode: u32,
    device: u64,
    inode: u64,
    contents: FileIdentity,
}

impl Profile {
    fn new(meta: &fs::Metadata, contents: FileIdentity) -> Self {
        Self {
            mode: meta.mode() & 0o777,
            device: meta.dev(),
            inode: meta.ino(),
            contents,
        }
    }

    fn unchanged(&self, path: &Path) -> Result<Vec<u8>> {
        let meta = state::metadata(path)?;
        if !meta.is_file() {
            return Err(STALE.into());
        }
        let bytes = read(path, CLIENT_LIMIT)?;
        if *self != Self::new(&meta, FileIdentity::of(&bytes)) {
            return Err(STALE.into());
        }
        Ok(bytes)
    }

    // Stage and sync before the last ownership check. The staged inode also
    // identifies our edit for rollback, even if a new file has the same text.
    fn stage(&self, path: &Path, bytes: &[u8]) -> Result<(tempfile::NamedTempFile, Self)> {
        let parent = path.parent().ok_or("Missing client profile parent.")?;
        guarded(parent)?;
        let mut stage = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        stage.write_all(bytes).map_err(|e| e.to_string())?;
        let file = stage.as_file();
        file.set_permissions(fs::Permissions::from_mode(self.mode))
            .map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        let updated = Self::new(
            &file.metadata().map_err(|e| e.to_string())?,
            FileIdentity::of(bytes),
        );
        Ok((stage, updated))
    }

    fn publish(&self, path: &Path, staged: (tempfile::NamedTempFile, Self)) -> Result<Self> {
        self.unchanged(path)?;
        staged.0.persist(path).map_err(|e| e.to_string())?;
        Ok(staged.1)
    }

    fn replace(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        self.publish(path, self.stage(path, bytes)?)?;
        sync_dir(path.parent().unwrap())
    }
}

fn vacant(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e.to_string()),
        Ok(_) => Ok(false),
    }
}

fn prepare(root: &Path, inspect: &impl Fn(&Path, &Settings) -> Result<Clients>) -> Result<Removal> {
    state::check_lock(root)?;
    let stamp = state::stamp(root)?;
    let (settings, build) = state::installation(root)?;
    let clients = inspect(root, &settings)?;
    let mut originals = Vec::new();
    let mut profiles = Vec::new();
    for binding in &clients.bindings {
        let meta = state::metadata(&binding.path)?;
        let original = Profile::new(&meta, binding.before.clone());
        original.unchanged(&binding.path)?;
        profiles.push(json!({
            "name": binding.name, "destination": binding.path,
            "backup": format!("{}.before", binding.name),
            "before": original, "after": FileIdentity::of(&binding.after),
        }));
        originals.push(original);
    }
    let mut skills = Vec::new();
    for (index, skill) in clients.skills.iter().enumerate() {
        let meta = state::metadata(skill)?;
        if meta.dev() != state::metadata(root)?.dev() {
            return Err("Cannot safely move a skill across volumes.".into());
        }
        skills.push(json!({
            "destination": skill, "backup": format!("skill-{index}"),
            "inode": meta.ino(), "files": storage::inventory(skill, 2 * 1024 * 1024)?,
        }));
    }
    if state::stamp(root)? != stamp {
        return Err(STALE.into());
    }
    let mut manifest = json!({
        "format": 1, "installation": root, "backup": "installation", "stamp": stamp,
        "clients": profiles, "skills": skills,
        "preserved_skills": clients.preserved, "preserved_clients": clients.preserved_clients,
    });
    // Archives from earlier failed or restored attempts are never overwritten.
    for attempt in 0..100 {
        manifest["attempt"] = json!(attempt);
        let review =
            FileIdentity::of(&serde_json::to_vec(&manifest).map_err(|e| e.to_string())?).sha256;
        let archive = root.with_file_name(format!(".inkscape-mcp-removed-{review}"));
        if vacant(&archive)? {
            let busy = state::idle(root).is_err();
            let summary = json!({
                "uninstalled": false, "review_id": review, "installation": root,
                "archive": archive, "runtime_build": build, "clients": clients.bindings.iter().map(|b| &b.name).collect::<Vec<_>>(),
                "client_paths": clients.bindings.iter().map(|b| &b.path).collect::<Vec<_>>(),
                "skills": clients.skills, "preserved_skills": clients.preserved,
                "preserved_clients": clients.preserved_clients, "active_connections": busy,
                "can_apply": !busy, "client_reconnect_required": false,
            });
            return Ok(Removal {
                summary,
                archive,
                manifest,
                stamp,
                settings,
                clients,
                originals,
            });
        }
    }
    Err("No unused private removal archive location available.".into())
}

pub(super) fn interrupted(root: &Path) -> Result<bool> {
    vacant(&root.join(recovery::JOURNAL)).map(|empty| !empty)
}

pub fn review(root: &Path) -> Result<Value> {
    review_with(root, &clients::inspect)
}

fn review_with(
    root: &Path,
    inspect: &impl Fn(&Path, &Settings) -> Result<Clients>,
) -> Result<Value> {
    let _staging = Lock::staging(root)?;
    if !vacant(&root.join(recovery::JOURNAL))? {
        return recovery::review(root, inspect);
    }
    Ok(prepare(root, inspect)?.summary)
}

fn move_directory(source: &Path, target: &Path) -> Result<()> {
    guarded(source)?;
    guarded(target.parent().ok_or("Missing archive parent.")?)?;
    if !vacant(target)? {
        return Err("Removal destination occupied. Existing files were preserved.".into());
    }
    fs::rename(source, target).map_err(|e| e.to_string())
}

impl Removal {
    fn backup(&self, root: &Path) -> Result<()> {
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&self.archive)
            .map_err(|e| e.to_string())?;
        sync_dir(root.parent().unwrap())?;
        storage::write_json(&self.archive.join("manifest.json"), &self.manifest)?;
        for (binding, original) in self.clients.bindings.iter().zip(&self.originals) {
            let before = original.unchanged(&binding.path)?;
            storage::write(
                &self.archive.join(format!("{}.before", binding.name)),
                &before,
            )?;
        }
        Ok(())
    }

    fn skill_backup(&self, i: usize) -> PathBuf {
        self.archive.join(format!("skill-{i}"))
    }

    // Never undo a later user edit. Keep all original files available for
    // manual recovery even when a partial attempt was rolled back cleanly.
    fn verify_skill(&self, root: &Path, index: usize, path: &Path) -> Result<()> {
        if !clients::pristine_skill(root, path)?
            || self.manifest["skills"][index]["inode"] != state::metadata(path)?.ino()
            || self.manifest["skills"][index]["files"]
                != json!(storage::inventory(path, 2 * 1024 * 1024)?)
        {
            return Err(STALE.into());
        }
        Ok(())
    }

    fn restore(&self, root: &Path, published: &[Profile], skills: usize) -> bool {
        let mut restored = true;
        for i in (0..skills).rev() {
            let skill = &self.clients.skills[i];
            restored &= self
                .verify_skill(root, i, &self.skill_backup(i))
                .and_then(|_| move_directory(&self.skill_backup(i), skill))
                .and_then(|_| sync_dir(skill.parent().unwrap()))
                .and_then(|_| sync_dir(&self.archive))
                .is_ok();
        }
        for (binding, profile) in self.clients.bindings.iter().zip(published).rev() {
            let restore = || -> Result<()> {
                let path = self.archive.join(format!("{}.before", binding.name));
                if !state::metadata(&path)?.is_file() {
                    return Err(STALE.into());
                }
                let before = read(&path, CLIENT_LIMIT)?;
                if FileIdentity::of(&before) != binding.before {
                    return Err(STALE.into());
                }
                profile.replace(&binding.path, &before)
            };
            restored &= restore().is_ok();
        }
        restored
    }

    fn detach(
        &self,
        root: &Path,
        inspect: &impl Fn(&Path, &Settings) -> Result<Clients>,
    ) -> Result<()> {
        let staged = self
            .clients
            .bindings
            .iter()
            .zip(&self.originals)
            .map(|(binding, original)| original.stage(&binding.path, &binding.after))
            .collect::<Result<Vec<_>>>()?;
        let journal = recovery::Journal::begin(
            root,
            self,
            staged.iter().map(|(_, profile)| profile.clone()).collect(),
        )?;
        let mut published = Vec::new();
        let mut skills = 0;
        let result = (|| {
            for ((binding, original), staged) in self
                .clients
                .bindings
                .iter()
                .zip(&self.originals)
                .zip(staged)
            {
                published.push(original.publish(&binding.path, staged)?);
                sync_dir(binding.path.parent().unwrap())?;
            }
            for (i, skill) in self.clients.skills.iter().enumerate() {
                self.verify_skill(root, i, skill)?;
                move_directory(skill, &self.skill_backup(i))?;
                skills += 1;
                sync_dir(skill.parent().unwrap())?;
                sync_dir(&self.archive)?;
            }
            let remaining = inspect(root, &self.settings)?;
            if !remaining.bindings.is_empty()
                || !remaining.skills.is_empty()
                || state::stamp(root)? != self.stamp
            {
                return Err(STALE.into());
            }
            for (binding, profile) in self.clients.bindings.iter().zip(&published) {
                profile.unchanged(&binding.path)?;
            }
            state::idle(root)?;
            journal.verify(root)?;
            move_directory(root, &self.archive.join("installation"))
        })();
        if let Err(e) = result {
            let message = if journal.verify(root).is_ok()
                && self.restore(root, &published, skills)
                && journal.retire(root).is_ok()
            {
                "Removal stopped. Original files are backed up"
            } else {
                "Automatic recovery incomplete. Check the original files"
            };
            return Err(format!("{e} {message} in {}.", self.archive.display()));
        }
        // The root rename commits removal. A later sync failure must not
        // reattach profiles pointing at an installation that no longer exists.
        sync_dir(&self.archive)
            .and_then(|_| sync_dir(root.parent().unwrap()))
            .map_err(|e| {
                format!(
                    "The installation was moved to {} but the move could not be synced: {e}",
                    self.archive.display()
                )
            })
    }
}

fn apply_with(
    root: &Path,
    review_id: &str,
    inspect: &impl Fn(&Path, &Settings) -> Result<Clients>,
) -> Result<Value> {
    if !hash(review_id) {
        return Err("A matching removal review is required.".into());
    }
    state::check_lock(root)?;
    let _lock = Lock::for_removal(root, std::time::Duration::ZERO)?;
    let _staging = Lock::staging(root)?;
    if !vacant(&root.join(recovery::JOURNAL))? {
        return recovery::apply(root, review_id, inspect);
    }
    let mut plan = prepare(root, inspect)?;
    if plan.summary["review_id"] != review_id {
        return Err(STALE.into());
    }
    state::idle(root)?;
    plan.backup(root)?;
    plan.detach(root, inspect)?;
    plan.summary["uninstalled"] = json!(true);
    plan.summary["can_apply"] = json!(false);
    plan.summary["client_reconnect_required"] = json!(!plan.clients.bindings.is_empty());
    Ok(plan.summary)
}

pub fn apply(root: &Path, review_id: &str) -> Result<Value> {
    apply_with(root, review_id, &clients::inspect)
}

/// Disconnect only the current profile, keeping other registrations as vetoes.
pub fn disconnect(root: &Path, name: &str) -> Result<()> {
    let lock = if !vacant(&root.join("update.lock"))? {
        Some(Lock::acquire(root)?)
    } else {
        None
    };
    crate::client_management::disconnect_binding(name, &root.join("bin/inkscape-mcp-launcher"))
        .map_err(|e| e.to_string())?;
    if lock.is_some() {
        let binding = crate::client_management::installation_bindings()
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|b| b.name == name)
            .ok_or("Cannot confirm the disconnected profile.")?;
        if binding.entry?.is_none() {
            super::client_profiles::detached(root, &binding.config)?;
        }
    }
    Ok(())
}
