//! Crash recovery for removal. The initial plan is immutable in a private
//! sibling. A marker moves with the installation at the commit boundary.
//! No path from either file is used as a destination without re-discovery.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const JOURNAL: &str = "uninstall-journal.json";
const CONFLICT: &str = "The interrupted removal no longer matches the installation, profile or backup. Keep the backup and review the files before continuing.";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Journal {
    format: u32,
    installation: PathBuf,
    directory: (u64, u64),
    archive: (u64, u64),
    removal: String,
    published: Vec<Profile>,
}

fn directory(path: &Path) -> Result<(u64, u64)> {
    let meta = state::metadata(path)?;
    if !meta.is_dir() {
        return Err(CONFLICT.into());
    }
    Ok((meta.dev(), meta.ino()))
}

impl Journal {
    pub(super) fn begin(root: &Path, plan: &Removal, published: Vec<Profile>) -> Result<Self> {
        let record = Self {
            format: 1,
            installation: root.into(),
            directory: directory(root)?,
            archive: directory(&plan.archive)?,
            removal: plan.summary["review_id"].as_str().ok_or(CONFLICT)?.into(),
            published,
        };
        let mut file = tempfile::NamedTempFile::new_in(&plan.archive).map_err(|e| e.to_string())?;
        serde_json::to_writer(&mut file, &record).map_err(|e| e.to_string())?;
        file.as_file().sync_all().map_err(|e| e.to_string())?;
        file.persist_noclobber(root.join(JOURNAL))
            .map_err(|e| e.to_string())?;
        sync_dir(root)?;
        sync_dir(&plan.archive)?;
        record.verify(root)?;
        Ok(record)
    }

    pub(super) fn verify(&self, root: &Path) -> Result<PathBuf> {
        if self.format != 1
            || !hash(&self.removal)
            || self.installation != root
            || self.directory != directory(root)?
            || self.published.len() > 2
            || !state::metadata(&root.join(JOURNAL))?.is_file()
            || read(&root.join(JOURNAL), 64 * 1024)?
                != serde_json::to_vec(self).map_err(|_| CONFLICT)?
        {
            return Err(CONFLICT.into());
        }
        let archive = root.with_file_name(format!(".inkscape-mcp-removed-{}", self.removal));
        if self.archive != directory(&archive)?
            || state::metadata(&archive)?.mode() & 0o077 != 0
            || !vacant(&archive.join("installation"))?
        {
            return Err(CONFLICT.into());
        }
        Ok(archive)
    }

    pub(super) fn retire(&self, root: &Path) -> Result<()> {
        self.verify(root)?;
        fs::remove_file(root.join(JOURNAL)).map_err(|e| e.to_string())?;
        sync_dir(root)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    name: String,
    destination: PathBuf,
    backup: String,
    before: Profile,
    after: FileIdentity,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Skill {
    destination: PathBuf,
    backup: String,
    inode: u64,
    files: BTreeMap<String, FileIdentity>,
}

impl Skill {
    fn verify(&self, root: &Path, path: &Path) -> Result<()> {
        if state::metadata(path)?.ino() != self.inode
            || !clients::pristine_skill(root, path)?
            || storage::inventory(path, 2 * 1024 * 1024)? != self.files
        {
            return Err(CONFLICT.into());
        }
        Ok(())
    }
}

pub(super) struct Recovery {
    summary: Value,
    journal: Journal,
    parents: BTreeSet<PathBuf>,
    profiles: Vec<(PathBuf, Profile, Vec<u8>)>,
    skills: Vec<(PathBuf, Skill)>,
}

pub(super) fn load(
    root: &Path,
    inspect: &impl Fn(&Path, &Settings) -> Result<Clients>,
) -> Result<Recovery> {
    state::check_lock(root)?;
    let marker = root.join(JOURNAL);
    if !state::metadata(&marker)?.is_file() {
        return Err(CONFLICT.into());
    }
    let journal: Journal =
        serde_json::from_slice(&read(&marker, 64 * 1024)?).map_err(|_| CONFLICT)?;
    let archive = journal.verify(root)?;
    read_archive(root, &archive, journal, inspect)
        .map_err(|e| format!("{e} The previous setup is in {}.", archive.display()))
}

fn read_archive(
    root: &Path,
    archive: &Path,
    journal: Journal,
    inspect: &impl Fn(&Path, &Settings) -> Result<Clients>,
) -> Result<Recovery> {
    if !state::metadata(&archive.join("manifest.json"))?.is_file() {
        return Err(CONFLICT.into());
    }
    let manifest: Value = storage::json(&archive.join("manifest.json")).map_err(|_| CONFLICT)?;
    if manifest["format"] != 1
        || manifest["installation"] != json!(root)
        || FileIdentity::of(&serde_json::to_vec(&manifest).map_err(|_| CONFLICT)?).sha256
            != journal.removal
        || manifest["stamp"] != json!(state::stamp(root)?)
    {
        return Err(CONFLICT.into());
    }
    let bindings: Vec<Binding> =
        serde_json::from_value(manifest["clients"].clone()).map_err(|_| CONFLICT)?;
    let skills: Vec<Skill> =
        serde_json::from_value(manifest["skills"].clone()).map_err(|_| CONFLICT)?;
    if bindings.len() != journal.published.len() || skills.len() > 2 {
        return Err(CONFLICT.into());
    }
    let (settings, build) = state::installation(root)?;
    let current = inspect(root, &settings)?;
    let mut profiles = Vec::new();
    let mut names = Vec::new();
    let mut seen = BTreeSet::new();
    let mut parents = BTreeSet::new();
    for (entry, published) in bindings.into_iter().zip(&journal.published) {
        let (path, skill) = current.paths.get(&entry.name).ok_or(CONFLICT)?;
        if !seen.insert(path)
            || entry.destination != *path
            || entry.backup != format!("{}.before", entry.name)
            || published.contents != entry.after
            || published.mode != entry.before.mode
            || published.device != entry.before.device
        {
            return Err(CONFLICT.into());
        }
        let backup = archive.join(&entry.backup);
        if !state::metadata(&backup)?.is_file() {
            return Err(CONFLICT.into());
        }
        let bytes = read(&backup, CLIENT_LIMIT)?;
        if FileIdentity::of(&bytes) != entry.before.contents
            || clients::detached_identity(root, &entry.name, skill, &bytes)? != entry.after
        {
            return Err(CONFLICT.into());
        }
        let meta = state::metadata(path)?;
        parents.insert(path.parent().ok_or(CONFLICT)?.to_owned());
        // A previous recovery may have already restored a profile using a
        // fresh inode. In that case it needs no write of any kind.
        if meta.is_file()
            && meta.mode() & 0o777 == entry.before.mode
            && read(path, CLIENT_LIMIT)? == bytes
        {
            continue;
        }
        published.unchanged(path).map_err(|_| CONFLICT)?;
        profiles.push((path.clone(), published.clone(), bytes));
        names.push(entry.name);
    }
    let mut pending = Vec::new();
    for (index, skill) in skills.into_iter().enumerate() {
        let (name, (_, path)) = current
            .paths
            .iter()
            .find(|(_, (_, p))| *p == skill.destination)
            .ok_or(CONFLICT)?;
        if !seen.insert(path)
            || !settings.skills.contains(path)
            || current.preserved_clients.contains(name)
            || skill.backup != format!("skill-{index}")
        {
            return Err(CONFLICT.into());
        }
        let backup = archive.join(&skill.backup);
        parents.insert(path.parent().ok_or(CONFLICT)?.to_owned());
        parents.insert(archive.to_owned());
        if vacant(&backup)? {
            skill.verify(root, path)?;
        } else {
            if !vacant(path)? {
                return Err(CONFLICT.into());
            }
            skill.verify(root, &backup)?;
            pending.push((backup, skill));
        }
    }
    let paths: Vec<_> = profiles.iter().map(|(path, _, _)| path).collect();
    let skills: Vec<_> = pending.iter().map(|(_, s)| &s.destination).collect();
    // A removal approval cannot authorize recovery. Any progress during
    // an interrupted recovery also requires review of the remaining work.
    let review = FileIdentity::of(
        &serde_json::to_vec(&("recover-removal-v1", &journal, &paths, &skills))
            .map_err(|_| CONFLICT)?,
    )
    .sha256;
    let busy = state::idle(root).is_err();
    let summary = json!({
        "uninstalled":false, "recovery_required":true,"review_id":review,
        "installation":root,"archive":archive,"runtime_build":build,
        "clients":names,"client_paths":paths,"skills":skills,
        "preserved_skills":current.preserved,"preserved_clients":current.preserved_clients,
        "active_connections":busy,"can_apply":!busy,"client_reconnect_required":false,
    });
    Ok(Recovery {
        summary,
        journal,
        parents,
        profiles,
        skills: pending,
    })
}

pub(super) fn review(
    root: &Path,
    inspect: &impl Fn(&Path, &Settings) -> Result<Clients>,
) -> Result<Value> {
    Ok(load(root, inspect)?.summary)
}

pub(super) fn apply(
    root: &Path,
    token: &str,
    inspect: &impl Fn(&Path, &Settings) -> Result<Clients>,
) -> Result<Value> {
    let mut plan = load(root, inspect)?;
    if plan.summary["review_id"] != token {
        return Err(STALE.into());
    }
    state::idle(root)?;
    for (source, skill) in &plan.skills {
        plan.journal.verify(root)?;
        skill.verify(root, source)?;
        move_directory(source, &skill.destination)?;
        sync_dir(skill.destination.parent().unwrap())?;
        sync_dir(source.parent().unwrap())?;
    }
    for (path, published, original) in &plan.profiles {
        plan.journal.verify(root)?;
        published.replace(path, original)?;
    }
    let remaining = load(root, inspect)?;
    if !remaining.skills.is_empty() || !remaining.profiles.is_empty() {
        return Err(CONFLICT.into());
    }
    // A previous attempt may have renamed an entry but failed to sync its
    // parent. Visibility on retry alone does not establish durability.
    remaining.sync_parents(sync_dir)?;
    plan.journal.retire(root)?;
    plan.summary["recovered"] = json!(true);
    plan.summary["recovery_required"] = json!(false);
    plan.summary["can_apply"] = json!(false);
    plan.summary["client_reconnect_required"] = json!(!plan.profiles.is_empty());
    Ok(plan.summary)
}

impl Recovery {
    pub(super) fn sync_parents(&self, sync: impl Fn(&Path) -> Result<()>) -> Result<()> {
        for parent in &self.parents {
            guarded(parent)?;
            sync(parent)?;
        }
        Ok(())
    }
}
