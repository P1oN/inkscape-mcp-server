//! Temporary Manager files have exactly one owner. Never search for previous
//! preparations, or infer ownership from the name of an application alone.
use super::*;
use std::os::{
    fd::AsRawFd,
    unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    },
};

type Inventory = BTreeMap<String, FileIdentity>;
const CHANGED: &str = "Manager preparation changed; files preserved.";

pub(super) fn directory(path: &Path) -> Result<fs::File> {
    #[cfg(target_os = "macos")]
    let flags = libc::O_DIRECTORY | libc::O_NOFOLLOW_ANY;
    #[cfg(not(target_os = "macos"))]
    let flags = libc::O_DIRECTORY | libc::O_NOFOLLOW;
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(flags)
        .open(path)
        .map_err(|e| e.to_string())
}

// Refuse special files before reading a plan or receipt. In particular a
// FIFO must not make an attempted cancellation block indefinitely.
pub(super) fn regular(path: &Path) -> Result<fs::Metadata> {
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.nlink() != 1 {
        return Err(CHANGED.into());
    }
    Ok(meta)
}

fn same_dir(file: &fs::File, path: &Path) -> Result<()> {
    let opened = file.metadata().map_err(|e| e.to_string())?;
    let current = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !current.is_dir()
        || current.dev() != opened.dev()
        || current.ino() != opened.ino()
        || current.uid() != unsafe { libc::geteuid() }
    {
        return Err(CHANGED.into());
    }
    Ok(())
}

/// Only the private extraction directory is disposable as a unit. The
/// adjacent application stage must additionally match the approved inventory.
pub(super) struct Scratch {
    path: PathBuf,
    dir: fs::File,
    stage: Option<Inventory>,
    armed: bool,
}

impl Scratch {
    pub(super) fn create(path: &Path, stage: Option<&Inventory>) -> Result<Self> {
        destination_parent(path.parent().ok_or(CHANGED)?)?;
        fs::DirBuilder::new()
            .mode(0o700)
            .create(path)
            .map_err(|e| e.to_string())?;
        let dir = directory(path)?;
        same_dir(&dir, path)?;
        Ok(Self {
            path: path.to_owned(),
            dir,
            stage: stage.cloned(),
            armed: true,
        })
    }
    pub(super) fn path(&self) -> &Path {
        &self.path
    }
    pub(super) fn keep(mut self) {
        self.armed = false;
    }
    pub(super) fn close(mut self) -> Result<()> {
        self.armed = false;
        self.discard()
    }
    fn discard(&self) -> Result<()> {
        if let Some(files) = &self.stage {
            // A failed copy may have populated only part of its inventory.
            remove_stage(&self.path, &self.dir, files, false)
        } else {
            guarded(&self.path)?;
            same_dir(&self.dir, &self.path)?;
            fs::remove_dir_all(&self.path).map_err(|e| e.to_string())
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if self.armed {
            let _ = self.discard();
        }
    }
}

pub(super) fn unpack(archive: &Path, base: &Path) -> Result<Scratch> {
    let path = base.join(format!(".manager-extract-{}.noindex", uuid::Uuid::new_v4()));
    let unpack = Scratch::create(&path, None)?;
    super::super::archive::extract(archive, unpack.path(), Path::new("inkscape-mcp-launcher"))
        .map_err(|e| e.to_string())?;
    Ok(unpack)
}

/// Delete only the recorded names, children first. A late addition stays in
/// place and prevents the final rmdir. Never follow a replaced ancestor.
fn unlink(path: &Path, expected: &fs::Metadata) -> Result<()> {
    let parent = directory(path.parent().ok_or(CHANGED)?)?;
    let name = std::ffi::CString::new(path.file_name().ok_or(CHANGED)?.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: Both operations address a single component relative to the same pinned
    // directory. fstatat initializes stat on success and does not follow links.
    if unsafe {
        libc::fstatat(
            parent.as_raw_fd(),
            name.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } != 0
    {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let stat = unsafe { stat.assume_init() };
    if stat.st_dev as u64 != expected.dev()
        || stat.st_ino != expected.ino()
        || (expected.is_file()
            && (stat.st_nlink != 1
                || stat.st_size as u64 != expected.len()
                || stat.st_ctime != expected.ctime()
                || stat.st_ctime_nsec != expected.ctime_nsec()))
    {
        return Err(CHANGED.into());
    }
    let flags = if expected.is_dir() {
        libc::AT_REMOVEDIR
    } else {
        0
    };
    if unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), flags) } != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(())
}

fn checked_entries(
    stage: &Path,
    dir: &fs::File,
    expected: &Inventory,
    complete: bool,
) -> Result<Vec<(PathBuf, fs::Metadata)>> {
    same_dir(dir, stage)?;
    let device = dir.metadata().map_err(|e| e.to_string())?.dev();
    let mut pending = vec![stage.to_owned()];
    let mut checked = Vec::new();
    let mut count = 0;
    let mut bytes = 0;
    while let Some(path) = pending.pop() {
        super::super::instructions::guarded_read(&path)?;
        let meta = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if meta.dev() != device || meta.uid() != unsafe { libc::geteuid() } {
            return Err(CHANGED.into());
        }
        let relative = path
            .strip_prefix(stage)
            .map_err(|_| CHANGED)?
            .to_str()
            .ok_or(CHANGED)?;
        if meta.is_dir() {
            if !relative.is_empty() {
                let prefix = format!("{relative}/");
                if !expected
                    .range(prefix.clone()..)
                    .next()
                    .is_some_and(|(s, _)| s.starts_with(&prefix))
                {
                    return Err(CHANGED.into());
                }
            }
            for child in fs::read_dir(&path).map_err(|e| e.to_string())? {
                if pending.len() + checked.len() >= 49_999 {
                    return Err("Manager stage exceeds cleanup entry limit.".into());
                }
                pending.push(child.map_err(|e| e.to_string())?.path());
            }
        } else {
            let id = expected.get(relative).ok_or(CHANGED)?;
            if !meta.is_file()
                || meta.nlink() != 1
                || meta.len() != id.bytes
                || id.bytes > 1024 * 1024 * 1024 - bytes
            {
                return Err(CHANGED.into());
            }
            bytes += id.bytes;
            if FileIdentity::of(&super::super::instructions::read(&path, id.bytes)?) != *id {
                return Err(CHANGED.into());
            }
            count += 1;
        }
        checked.push((path, meta));
    }
    if complete && (expected.is_empty() || count != expected.len()) {
        return Err(CHANGED.into());
    }
    idle(stage)?;
    same_dir(dir, stage)?;
    Ok(checked)
}

fn remove_stage(stage: &Path, dir: &fs::File, expected: &Inventory, complete: bool) -> Result<()> {
    for (path, meta) in checked_entries(stage, dir, expected, complete)?
        .into_iter()
        .rev()
    {
        unlink(&path, &meta)?;
    }
    sync_dir(stage.parent().ok_or(CHANGED)?)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PreparationKind {
    Offline,
    Online,
}

/// Read-only startup hint. No activation token is returned, and cancellation
/// still loads and verifies the complete plan under both locks. A damaged
/// record must never prevent the installed Manager from opening.
pub(super) fn pending_update(root: &Path, source: &Path) -> Option<Value> {
    let plan = pending_plan(root).ok()??;
    discard_review(root, source, &plan)
}

fn retired(plan: &Plan) -> PathBuf {
    plan.stage
        .with_file_name(format!(".inkscape-mcp-manager-discard-{}.noindex", plan.id))
}

// Only the signed Manager serving this request needs to be present. The
// original disk image may have been ejected or the installed app replaced.
fn discard_context(root: &Path, source: &Path, plan: &Plan) -> Result<()> {
    let retired = retired(plan);
    if !uuid::Uuid::parse_str(&plan.id).is_ok_and(|uuid| uuid.to_string() == plan.id)
        || [source, root].iter().any(|path| {
            path.starts_with(&plan.stage)
                || path.starts_with(&retired)
                || path.starts_with(&plan.backup)
        })
        || !absent(&plan.backup)
    {
        return Err(CHANGED.into());
    }
    if let Some(online) = &plan.online {
        if plan.source != source || plan.target != source || online.manifest.files != plan.after {
            return Err(CHANGED.into());
        }
        online.manifest.validate()?;
    } else {
        if !plan.source.is_absolute()
            || plan.source.starts_with(&plan.target)
            || plan.source.starts_with(&plan.stage)
            || plan.source.starts_with(&plan.backup)
            || plan.source.starts_with(&retired)
        {
            return Err(CHANGED.into());
        }
        if source != plan.source {
            idle(&plan.source)?;
        }
    }
    no_other_transaction(root)?;
    cancellation_receipts(root, plan)
}

pub(super) fn discard_review(root: &Path, source: &Path, plan: &Plan) -> Option<Value> {
    discard_context(root, source, plan).ok()?;
    if plan.retiring.is_none() {
        let dir = directory(&plan.stage).ok()?;
        if plan.online.is_none() {
            require_current_plan(root, plan).ok()?;
            verify_stage(plan, &dir).ok()?;
        }
    }
    if let Some(online) = &plan.online {
        return Some(json!({"preparation_id":plan.id,"tag":online.manifest.tag,"online":true}));
    }
    Some(json!({"preparation_id":plan.id,"online":false}))
}

fn verify_stage(plan: &Plan, dir: &fs::File) -> Result<()> {
    checked_entries(&plan.stage, dir, &plan.after, true)?;
    regular(&plan.stage.join("Contents/Info.plist"))?;
    verify(&plan.stage)?;
    if plan.online.is_some()
        && crate::client_management::signature_team(&plan.stage)
            .map_err(|e| e.to_string())?
            .as_deref()
            != Some(release::PUBLISHER)
    {
        return Err(CHANGED.into());
    }
    Ok(())
}

fn cancellation_receipts(root: &Path, plan: &Plan) -> Result<()> {
    let id = plan.id.as_str();
    let recovery = root.join("manager-recovery.json");
    for receipt in [&recovery, &root.join("manager-last.json")] {
        if !absent(receipt) {
            regular(receipt)?;
        }
    }
    let recovered = if absent(&recovery) {
        false
    } else {
        let receipt = json::<Value>(&recovery)?;
        let restored = receipt["preparation_id"].as_str().ok_or(CHANGED)?;
        if receipt != json!({"state":"recovered","preparation_id":restored}) {
            return Err(CHANGED.into());
        }
        restored == id
    };
    if plan.online.is_none() && recovered
        || !absent(&root.join("manager-last.json")) && load(root, "manager-last.json")?.id == id
    {
        return Err("A completed or recovered Manager preparation cannot be cancelled.".into());
    }
    if let Some(online) = &plan.online {
        regular(&root.join("manager-outcome.json"))?;
        let outcome = json::<Value>(&root.join("manager-outcome.json"))?;
        // A failed handoff can replace the original prepared receipt. If the
        // coordinator died during recovery it can also leave that receipt in
        // place. Neither outcome authorizes activation. Cancellation still
        // requires proof of the signed stage. Only activation requires that
        // the user has not replaced the installed app.
        let failed = outcome["error"].is_string()
            && outcome == json!({"error":outcome["error"],"preparation_id":id});
        if online.profile != profile()?
            || !(failed
                || outcome == prepared_receipt(id, false)
                || recovered && outcome == prepared_receipt(id, true))
        {
            return Err(CHANGED.into());
        }
    }
    Ok(())
}

/// Cancel only the current app's matching unactivated review. In particular,
/// the online archive, bootstrap backups and the recovery plan are not scratch.
pub fn cancel_preparation(root: &Path, id: &str, expected: PreparationKind) -> Result<Value> {
    if !uuid::Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id) {
        return Err("Invalid Manager preparation ID.".into());
    }
    let source = current_app()?;
    guarded(&root.join("update.lock"))?;
    let _root_lock = Lock::acquire(root)?;
    regular(&root.join("manager-prepared.json"))?;
    let mut plan = checked_plan(root, "manager-prepared.json")?;
    let _app_lock = Lock::manager(&plan_parent(&plan)?)?;
    cancel_from(root, &mut plan, &source, id, expected)
}

fn cancel_from(
    root: &Path,
    plan: &mut Plan,
    source: &Path,
    id: &str,
    expected: PreparationKind,
) -> Result<Value> {
    if plan.id != id || plan.online.is_some() != (expected == PreparationKind::Online) {
        return Err(CHANGED.into());
    }
    let prepared = root.join("manager-prepared.json");
    regular(&prepared)?;
    discard_context(root, source, plan)?;
    require_current_plan(root, plan)?;
    regular(&source.join("Contents/Info.plist"))?;
    verify(source)?;
    if plan.online.is_some() {
        idle(&base(root, plan))?;
    }
    let retired = retired(plan);
    if !absent(&plan.stage) {
        retire_stage(root, plan, &retired)?;
    }
    let identity = plan.retiring.ok_or(CHANGED)?;
    let metadata = regular(&prepared)?;
    require_current_plan(root, plan)?;
    if !absent(&plan.stage) || !absent(&plan.backup) {
        return Err(CHANGED.into());
    }
    if !absent(&retired) {
        let dir = directory(&retired)?;
        same_dir(&dir, &retired)?;
        if directory_identity(&dir)? != identity {
            return Err(CHANGED.into());
        }
        // Only this previously verified inode can contain a partial inventory.
        // Never remove an entry that fails its original digest or linkage checks.
        remove_stage(&retired, &dir, &plan.after, false)?;
    }
    if !absent(&plan.stage) || !absent(&retired) {
        return Err(CHANGED.into());
    }
    sync_dir(plan.stage.parent().ok_or(CHANGED)?)?;
    require_current_plan(root, plan)?;
    unlink(&prepared, &metadata)?;
    sync_dir(root)?;
    Ok(json!({"manager_cancelled":true,"preparation_id":id,"stage_removed":true}))
}

fn directory_identity(dir: &fs::File) -> Result<(u64, u64)> {
    let meta = dir.metadata().map_err(|e| e.to_string())?;
    Ok((meta.dev(), meta.ino()))
}

// Disable activation durably before the rename. Until then, even a retry
// still needs the complete bundle and a valid signature.
fn retire_stage(root: &Path, plan: &mut Plan, retired: &Path) -> Result<()> {
    let dir = directory(&plan.stage)?;
    let identity = directory_identity(&dir)?;
    if !absent(retired) || plan.retiring.is_some_and(|expected| expected != identity) {
        return Err(CHANGED.into());
    }
    verify_stage(plan, &dir)?;
    no_other_transaction(root)?;
    require_current_plan(root, plan)?;
    if plan.retiring.is_none() {
        plan.retiring = Some(identity);
        write_json(&root.join("manager-prepared.json"), plan)?;
    }
    require_current_plan(root, plan)?;
    if !absent(&plan.backup) {
        return Err(CHANGED.into());
    }
    idle(&plan.stage)?;
    same_dir(&dir, &plan.stage)?;
    dir.set_permissions(fs::Permissions::from_mode(0o700))
        .map_err(|e| e.to_string())?;
    rename_exclusive(&plan.stage, retired)?;
    same_dir(&dir, retired)?;
    sync_dir(plan.stage.parent().ok_or(CHANGED)?)
}

#[cfg(target_os = "macos")]
fn rename_exclusive(stage: &Path, retired: &Path) -> Result<()> {
    let parent = directory(stage.parent().ok_or(CHANGED)?)?;
    let name = |path: &Path| {
        std::ffi::CString::new(path.file_name().ok_or(CHANGED)?.as_bytes()).map_err(|_| CHANGED)
    };
    let from = name(stage)?;
    let to = name(retired)?;
    // SAFETY: these are single path components under the same open directory.
    // RENAME_EXCL refuses even an empty directory racing the retirement.
    if unsafe {
        libc::renameatx_np(
            parent.as_raw_fd(),
            from.as_ptr(),
            parent.as_raw_fd(),
            to.as_ptr(),
            libc::RENAME_EXCL,
        )
    } != 0
    {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn rename_exclusive(_stage: &Path, _retired: &Path) -> Result<()> {
    Err("Manager relocation requires macOS".into())
}

#[cfg(test)]
mod tests;
