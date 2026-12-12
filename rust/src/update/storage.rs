use super::{
    instructions::{guarded, guarded_read, read},
    manifests::*,
};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::Path,
    time::{Duration, Instant},
};

pub fn json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    serde_json::from_slice(&read(path, 2 * 1024 * 1024)?).map_err(|e| e.to_string())
}
pub fn sync_dir(path: &Path) -> Result<()> {
    fs::File::open(path)
        .and_then(|f| f.sync_all())
        .map_err(|e| e.to_string())
}
pub fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().ok_or("missing output parent")?;
    guarded(parent)?;
    if path.exists() || path.is_symlink() {
        guarded(path)?;
    }
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    temp.write_all(bytes)
        .and_then(|_| temp.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    temp.persist(path).map_err(|e| e.to_string())?;
    sync_dir(parent)
}
pub fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    write(
        path,
        &serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?,
    )
}
pub fn mkdir(path: &Path) -> Result<()> {
    if path.exists() || path.is_symlink() {
        guarded(path)?;
        if !path.is_dir() {
            return Err("managed directory is not a directory".into());
        }
        return Ok(());
    }
    let parent = path.parent().ok_or("missing directory parent")?;
    if !parent.exists() {
        mkdir(parent)?;
    }
    guarded(parent)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .mode(0o700)
            .create(path)
            .map_err(|e| e.to_string())?;
    }
    #[cfg(not(unix))]
    fs::create_dir(path).map_err(|e| e.to_string())?;
    sync_dir(parent)
}
pub struct Lock(fs::File);
impl Lock {
    pub fn acquire(root: &Path) -> Result<Self> {
        Self::acquire_wait(root, Duration::ZERO)
    }
    pub fn acquire_wait(root: &Path, timeout: Duration) -> Result<Self> {
        let lock = Self::for_removal(root, timeout)?;
        // Even staging an unrelated operation changes the reviewed inventory.
        if super::uninstall::interrupted(root)? {
            return Err("Removal was interrupted. Open the installed Manager and choose Restore connection before continuing.".into());
        }
        Ok(lock)
    }
    pub(super) fn for_removal(root: &Path, timeout: Duration) -> Result<Self> {
        guarded(root)?;
        let path = root.join("update.lock");
        Self::at(&path, timeout)
    }
    // Keep a Manager download and removal of the same installation mutually
    // exclusive while the ordinary launch lock is free for offline clients.
    pub(super) fn staging(root: &Path) -> Result<Self> {
        guarded(root)?;
        Self::manager(root)
    }
    pub(super) fn manager(parent: &Path) -> Result<Self> {
        super::manager_app::destination_parent(parent)?;
        // Lock the existing directory inode, not a private file in the shared
        // /Applications directory. Different administrators can open it without
        // changing permissions; no unlink/recreate can split the lock inode.
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY);
        }
        let file = options.open(parent).map_err(|e| e.to_string())?;
        let lock = Self::from_file(file, Duration::ZERO)?;
        super::manager_app::destination_parent(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let opened = lock.0.metadata().map_err(|e| e.to_string())?;
            let current = fs::symlink_metadata(parent).map_err(|e| e.to_string())?;
            if !opened.is_dir() || opened.dev() != current.dev() || opened.ino() != current.ino() {
                return Err("Manager destination parent changed while locking".into());
            }
        }
        Ok(lock)
    }
    fn at(path: &Path, timeout: Duration) -> Result<Self> {
        if path.exists() || path.is_symlink() {
            // Installation locks remain private regular files owned by this user.
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                let m = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
                if !m.is_file() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
                    return Err("unsafe update lock".into());
                }
            }
        }
        let mut options = fs::OpenOptions::new();
        options.read(true).write(true).create(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        }
        let file = options.open(path).map_err(|e| e.to_string())?;
        Self::from_file(file, timeout)
    }
    fn from_file(file: fs::File, timeout: Duration) -> Result<Self> {
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let deadline = Instant::now() + timeout;
            loop {
                if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
                    break;
                }
                let error = std::io::Error::last_os_error();
                if error.kind() != std::io::ErrorKind::WouldBlock {
                    return Err(error.to_string());
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err("another update/launch recovery is active; retry later".into());
                }
                std::thread::sleep(remaining.min(Duration::from_millis(25)));
            }
        }
        Ok(Self(file))
    }
}
impl Drop for Lock {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            unsafe {
                libc::flock(self.0.as_raw_fd(), libc::LOCK_UN);
            }
        }
    }
}
#[cfg(all(test, unix))]
mod directory_lock_tests {
    use super::*;
    #[test]
    fn parent_directory_lock_contends_across_processes_and_preopened_descriptors() {
        const KEY: &str = "INKSCAPE_MCP_DIRECTORY_LOCK_CHILD";
        if let Some(parent) = std::env::var_os(KEY) {
            assert!(Lock::manager(Path::new(&parent)).is_err());
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().canonicalize().unwrap();
        let lock = Lock::manager(&parent).unwrap();
        let previously_opened = fs::File::open(&parent).unwrap();
        assert!(Lock::from_file(fs::File::open(&parent).unwrap(), Duration::ZERO).is_err());
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "update::storage::directory_lock_tests::parent_directory_lock_contends_across_processes_and_preopened_descriptors"])
            .env(KEY, &parent)
            .spawn().unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success());
                break;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("owned directory-lock child timed out");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        drop(lock);
        let lock = Lock::from_file(previously_opened, Duration::ZERO).unwrap();
        assert!(Lock::manager(&parent).is_err());
        assert_eq!(fs::read_dir(&parent).unwrap().count(), 0);
        drop(lock);
        Lock::manager(&parent).unwrap();
    }
}
pub fn managed_relative(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 1024
        && !s.contains(['\\', '\n', '\r', '\0'])
        && std::path::Path::new(s)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
}
pub fn inventory(root: &Path, limit: u64) -> Result<BTreeMap<String, FileIdentity>> {
    inventory_with_local(root, limit, false)
}
pub fn inventory_with_local(
    root: &Path,
    limit: u64,
    skip_local: bool,
) -> Result<BTreeMap<String, FileIdentity>> {
    guarded_read(root)?;
    let mut pending = vec![root.to_path_buf()];
    let mut files = BTreeMap::new();
    let mut bytes = 0;
    while let Some(path) = pending.pop() {
        if skip_local && path == root.join(".inkscape-mcp-local") {
            continue;
        }
        if pending.len() + files.len() > 50000 {
            return Err("managed tree exceeds entry limit".into());
        }
        guarded_read(&path)?;
        let metadata = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if metadata.is_dir() {
            for entry in fs::read_dir(path).map_err(|e| e.to_string())? {
                pending.push(entry.map_err(|e| e.to_string())?.path());
            }
        } else if metadata.is_file() {
            bytes += metadata.len();
            if bytes > limit {
                return Err("managed tree exceeds byte limit".into());
            }
            let name = path
                .strip_prefix(root)
                .unwrap()
                .to_str()
                .ok_or("non-UTF8 managed path")?
                .to_string();
            if !managed_relative(&name) {
                return Err("unsafe managed file name".into());
            }
            files.insert(name, FileIdentity::of(&read(&path, limit)?));
        } else {
            return Err("special managed file refused".into());
        }
    }
    Ok(files)
}
pub fn copy_tree(source: &Path, target: &Path, limit: u64) -> Result<()> {
    let files = inventory(source, limit)?;
    mkdir(target)?;
    preserve_quarantine(source, target)?;
    for (name, id) in &files {
        let output = target.join(name);
        mkdir(output.parent().unwrap())?;
        write(&output, &read(&source.join(name), id.bytes)?)?;
        fs::set_permissions(
            &output,
            fs::metadata(source.join(name))
                .map_err(|e| e.to_string())?
                .permissions(),
        )
        .map_err(|e| e.to_string())?;
        preserve_quarantine(&source.join(name), &output)?;
    }
    if inventory(source, limit)? != files || inventory(target, limit)? != files {
        return Err("managed tree changed during copy".into());
    }
    Ok(())
}

// App tickets are ordinary Contents/CodeResources files, covered by the byte
// inventory. Preserve the separate macOS browser quarantine attribute too; a
// verified relocation must not silently remove the operating system's gate.
#[cfg(target_os = "macos")]
fn preserve_quarantine(source: &Path, target: &Path) -> Result<()> {
    use std::os::{fd::AsRawFd, unix::fs::OpenOptionsExt};
    guarded_read(source)?;
    guarded(target)?;
    let open = |path: &Path| -> Result<fs::File> {
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW_ANY | libc::O_NONBLOCK)
            .open(path)
            .map_err(|e| e.to_string())
    };
    let source = open(source)?;
    let name = c"com.apple.quarantine";
    let mut value = [0u8; 8192];
    let length = unsafe {
        libc::fgetxattr(
            source.as_raw_fd(),
            name.as_ptr(),
            value.as_mut_ptr().cast(),
            value.len(),
            0,
            0,
        )
    };
    if length < 0 {
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() == Some(libc::ENOATTR) {
            return Ok(());
        }
        return Err(format!("unable to preserve macOS quarantine: {error}"));
    }
    let target = open(target)?;
    if unsafe {
        libc::fsetxattr(
            target.as_raw_fd(),
            name.as_ptr(),
            value.as_ptr().cast(),
            length as usize,
            0,
            0,
        )
    } != 0
    {
        return Err(format!(
            "unable to preserve macOS quarantine: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}
#[cfg(not(target_os = "macos"))]
fn preserve_quarantine(_source: &Path, _target: &Path) -> Result<()> {
    Ok(())
}

#[cfg(all(test, target_os = "macos"))]
mod quarantine_tests {
    use super::*;
    #[test]
    fn bounded_copy_preserves_browser_gate_metadata_without_changing_bytes() {
        use std::os::fd::AsRawFd;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let source = root.join("source");
        mkdir(&source).unwrap();
        write(&source.join("ordinary.txt"), b"original").unwrap();
        let file = fs::File::open(&source).unwrap();
        let value = b"0081;00000000;SyntheticAcceptance;fixture";
        assert_eq!(
            unsafe {
                libc::fsetxattr(
                    file.as_raw_fd(),
                    c"com.apple.quarantine".as_ptr(),
                    value.as_ptr().cast(),
                    value.len(),
                    0,
                    0,
                )
            },
            0
        );
        let target = root.join("copy");
        copy_tree(&source, &target, 1024).unwrap();
        let file = fs::File::open(&target).unwrap();
        let mut actual = [0u8; 8192];
        let length = unsafe {
            libc::fgetxattr(
                file.as_raw_fd(),
                c"com.apple.quarantine".as_ptr(),
                actual.as_mut_ptr().cast(),
                actual.len(),
                0,
                0,
            )
        };
        assert_eq!(&actual[..length as usize], value);
        assert_eq!(fs::read(target.join("ordinary.txt")).unwrap(), b"original");
    }
}
