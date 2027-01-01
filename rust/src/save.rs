//! Save one validated working copy and protect managed sources and history.
use crate::{
    document::{Registry, verify_directory},
    transaction, validate,
    workspace::{Publication, PublishError, Workspace},
};
use serde_json::{Value, json};
use std::{
    fs::File,
    os::{fd::AsRawFd, unix::fs::MetadataExt},
    path::PathBuf,
};

#[cfg(test)]
thread_local! {
    static AFTER_SAVE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    static FAIL_RECORD_SYNC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

// Different documents and server processes may save to the same destination.
// The parent stays locked across rename, audit and any rollback.
struct Destination {
    root: usize,
    path: PathBuf,
    parent: File,
}

impl Destination {
    fn prepare(registry: &Registry, args: &Value, raw: &str) -> Result<Self, String> {
        let ws = &registry.workspace;
        let (root, path) = ws.check_output(raw, crate::arguments::string(args, "root_id")?)?;
        ws.check_artifact_path(root, &path)?;
        let absolute = ws.roots[root].join(&path);
        let resolved = absolute.canonicalize().unwrap_or(absolute);
        // A workspace root can itself be nested in another configured root.
        // Check every managed namespace before creating missing directories.
        if ws.roots.iter().any(|base| {
            resolved
                .strip_prefix(base)
                .ok()
                .and_then(|p| p.iter().next())
                .is_some_and(|name| name.eq_ignore_ascii_case(".inkscape-mcp"))
        }) {
            return Err("cannot overwrite a managed document file".into());
        }
        for managed in registry.entries.values() {
            if let Some(source) = managed.source.path() {
                let source = ws.roots[managed.root].join(source);
                if resolved.starts_with(source.canonicalize().unwrap_or(source)) {
                    return Err("cannot overwrite a managed document file".into());
                }
            }
        }
        let directory = path.parent().ok_or("invalid save destination")?;
        ws.ensure_directory(root, directory)?;
        let parent = ws.directory_file(root, directory)?;
        // SAFETY: this is our own pinned directory; closing releases its lock.
        if unsafe { libc::flock(parent.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err("save destination directory is busy or unavailable; retry".into());
        }
        let target = Self { root, path, parent };
        target.verify_parent(ws)?;
        Ok(target)
    }

    fn verify_parent(&self, ws: &Workspace) -> Result<(), String> {
        let current = ws.directory_file(self.root, self.path.parent().unwrap())?;
        verify_directory(&self.parent, &current)
            .map_err(|_| "save destination directory changed".into())
    }

    fn verify_previous(&self, ws: &Workspace, file: &File, bytes: &[u8]) -> Result<(), String> {
        let changed = "save destination changed during staging; inspect before retrying";
        let (current, data) = ws.read_tracked(self.root, &self.path, ws.max_output)?;
        let identity = |file: &File| {
            file.metadata()
                .map(|m| (m.dev(), m.ino()))
                .map_err(|_| changed)
        };
        if identity(file)? != identity(&current)? || data != bytes {
            return Err(changed.into());
        }
        Ok(())
    }
}

pub fn document(registry: &Registry, args: &Value) -> Result<Value, String> {
    let id = args["doc_id"].as_str().ok_or("doc_id must be a string")?;
    let overwrite = crate::arguments::boolean(args, "overwrite", false)?;
    let approval = crate::arguments::string(args, "approval_token")?;
    let vector_only = crate::arguments::boolean(args, "vector_only", false)?;
    let raw = args["dest_path"]
        .as_str()
        .ok_or("dest_path must be a string")?;
    let ws = &registry.workspace;
    let entry = registry.entries.get(id).ok_or("document id not found")?;
    let lock = entry.lock(ws)?;
    crate::recovery::recover_document(registry, &lock)?;
    let bytes = registry.working_bytes(id)?;
    let validation = validate::bytes(registry, id, &bytes)?;
    if vector_only {
        crate::vector_content::require(&bytes, ws.max_input)?;
    }
    lock.verify(ws)?;
    let target = Destination::prepare(registry, args, raw)?;
    let root = target.root;
    let path = &target.path;
    let kind = ws.file_kind(root, path)?;
    if kind == Some(libc::S_IFLNK) {
        return Err("cannot overwrite a symbolic link".into());
    }
    let overwritten = kind.is_some();
    if overwritten && (!overwrite || approval.is_none_or(str::is_empty)) {
        return Err(
            "destination already exists; overwriting requires overwrite=True and an approval_token"
                .into(),
        );
    }
    let risk = if overwritten { "high" } else { "medium" };
    transaction::policy(risk, approval)?;
    let previous = if overwritten {
        Some(
            ws.read_tracked(root, path, ws.max_output)
                .map_err(|_| "saved file could not be written")?,
        )
    } else {
        None
    };
    let mut record = transaction::record(
        id,
        "save_document_as",
        risk,
        json!({"dest_path":raw,"overwrite":overwrite,"vector_only":vector_only}),
        true,
    );
    let verify_working = || {
        if registry.working_bytes(id)? != bytes {
            return Err("working SVG changed during save; inspect before retrying".to_string());
        }
        lock.verify(ws)
    };
    let persist = |record: &Value| {
        lock.verify(ws).map_err(PublishError::BeforeRename)?;
        let file = transaction::persist_checked(registry, entry, record, || lock.verify(ws))?;
        #[cfg(test)]
        if FAIL_RECORD_SYNC.replace(false) {
            return Err(PublishError::DirectorySync(file));
        }
        drop(file);
        Ok(())
    };
    let discard = |mut record: Value, error: String| {
        record["status"] = json!("discarded");
        record["artifacts"] = json!([]);
        record["updated_at"] = json!(transaction::now());
        if persist(&record).is_err() {
            let operation = record["operation_id"].as_str().unwrap();
            return format!(
                "{error}. Save status is uncertain. Please inspect Operation Record {operation} before retrying."
            );
        }
        error
    };
    match persist(&record) {
        Ok(()) => (),
        Err(PublishError::BeforeRename(error)) => return Err(error),
        Err(error @ PublishError::DirectorySync(_)) => {
            return Err(discard(record, error.message()));
        }
    }
    let mode = if overwritten {
        Publication::Replace
    } else {
        Publication::Create
    };
    let write = ws.publish_checked(root, path, &bytes, mode, || {
        verify_working()?;
        if let Some((file, old)) = &previous {
            target.verify_previous(ws, file, old)?;
        }
        target.verify_parent(ws)
    });
    let (published, synced) = match write {
        Ok(file) => (file, true),
        Err(PublishError::BeforeRename(error)) => return Err(discard(record, error)),
        Err(PublishError::DirectorySync(file)) => (file, false),
    };
    let owned = published.metadata();
    #[cfg(test)]
    AFTER_SAVE.with(|hook| {
        if let Some(action) = hook.borrow_mut().take() {
            action();
        }
    });
    let verify_publication = |remove| {
        if ws.read(root, path, ws.max_input)? != bytes {
            return Err("saved file could not be verified after write".into());
        }
        let owned = owned.as_ref().map_err(|_| "saved file unavailable")?;
        lock.verify(ws)?;
        target.verify_parent(ws)?;
        ws.check_written(root, path, owned, remove)
    };
    let finish = (|| {
        if !synced {
            return Err("directory sync failed".into());
        }
        verify_working()?;
        verify_publication(false)?;
        record["status"] = json!("applied");
        record["artifacts"] = json!([path.to_string_lossy()]);
        record["updated_at"] = json!(transaction::now());
        persist(&record).map_err(PublishError::message)
    })();
    if let Err(error) = finish {
        let restored = match previous {
            Some((_, old)) if lock.verify(ws).is_ok() && target.verify_parent(ws).is_ok() => ws
                .atomic_write_checked(root, path, &old, || verify_publication(false))
                .is_ok(),
            Some(_) => false,
            None => verify_publication(true).is_ok(),
        };
        let error = if restored {
            error
        } else {
            "save persistence failed; destination recovery is required before retrying".into()
        };
        return Err(discard(record, error));
    }
    // Both the working head and the published file matched the validated bytes.
    Ok(json!({
        "doc_id":id, "artifact":ws.artifact_link(root,path),
        "saved_path":path.to_string_lossy(), "operation_id":record["operation_id"],
        "overwritten":overwritten, "pre_validation":validation, "post_validation":validation
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{style, workspace::Workspace};
    use std::{fs, path::Path};

    fn fixture() -> (tempfile::TempDir, Registry, String) {
        let temp = tempfile::tempdir().unwrap();
        let mut registry = Registry {
            workspace: Workspace {
                roots: vec![temp.path().canonicalize().unwrap()],
                max_input: 100000,
                max_output: 100000,
            },
            entries: indexmap::IndexMap::new(),
        };
        let id = registry.create(&json!({"width":10,"height":10})).unwrap()["doc_id"]
            .as_str()
            .unwrap()
            .to_owned();
        (temp, registry, id)
    }

    #[test]
    fn unreadable_artifact_path_leaves_no_directories_or_record() {
        let (temp, registry, id) = fixture();
        for count in [libc::PATH_MAX as usize / 199 + 1, 32] {
            let folders = vec!["x".repeat(198); count].join("/");
            let args = json!({"doc_id":id, "dest_path":format!("out/{folders}/final.svg")});
            assert!(
                document(&registry, &args).is_err(),
                "accepted unreadable artifact path with {count} folders"
            );
            assert!(!temp.path().join("out").exists());
        }
        let operations = temp
            .path()
            .join(registry.entries[&id].directory())
            .join("operations");
        assert_eq!(fs::read_dir(operations).unwrap().count(), 0);
    }

    #[test]
    fn busy_document_refuses_before_preparing_destination_and_can_retry() {
        let (temp, registry, id) = fixture();
        let lock = registry.entries[&id].lock(&registry.workspace).unwrap();
        let args = json!({"doc_id":id,"dest_path":"out/final.svg"});
        assert!(document(&registry, &args).is_err());
        assert!(!temp.path().join("out").exists());
        drop(lock);
        let destination = Destination::prepare(&registry, &args, "out/final.svg").unwrap();
        assert!(document(&registry, &args).unwrap_err().contains("busy"));
        assert!(!temp.path().join("out/final.svg").exists());
        drop(destination);
        let saved = document(&registry, &args).unwrap();
        assert_eq!(saved["pre_validation"], saved["post_validation"]);
    }

    #[test]
    fn pending_edit_is_recovered_before_save_reads_the_working_head() {
        let (temp, registry, id) = fixture();
        let entry = &registry.entries[&id];
        let lock = entry.lock(&registry.workspace).unwrap();
        let before = registry.working_bytes(&id).unwrap();
        let after = b"<svg/>";
        let mut record = transaction::record(&id, "set_fill", "medium", json!({}), true);
        let snapshot = transaction::snapshot_locked(
            &registry,
            &lock,
            Some("before"),
            record["operation_id"].as_str(),
        )
        .unwrap();
        record["snapshot_id"] = snapshot["snapshot_id"].clone();
        transaction::persist(&registry, entry, &record).unwrap();
        crate::recovery::prepare(&registry, &lock, &record, &before, after).unwrap();
        registry
            .workspace
            .atomic_write(entry.root, &entry.working(), after)
            .unwrap();
        drop(lock);

        document(&registry, &json!({"doc_id":id,"dest_path":"final.svg"})).unwrap();
        assert_eq!(fs::read(temp.path().join("final.svg")).unwrap(), before);
        assert_eq!(registry.working_bytes(&id).unwrap(), before);
    }

    #[test]
    fn unreadable_previous_destination_leaves_no_proposed_record() {
        let (temp, mut registry, id) = fixture();
        let path = temp.path().join("old.svg");
        fs::write(&path, b"preserve").unwrap();
        registry.workspace.max_output = 5;
        let args =
            json!({"doc_id":id,"dest_path":"old.svg","overwrite":true,"approval_token":"approved"});
        assert!(document(&registry, &args).is_err());
        assert_eq!(fs::read(path).unwrap(), b"preserve");
        let operations = temp
            .path()
            .join(registry.entries[&id].directory())
            .join("operations");
        assert_eq!(fs::read_dir(operations).unwrap().count(), 0);
    }

    #[test]
    fn save_cannot_overwrite_internal_state_even_with_approval() {
        let (temp, mut registry, id) = fixture();
        let path = ".inkscape-mcp/registry.json";
        let contents = fs::read(temp.path().join(path)).unwrap();
        let args =
            json!({"doc_id":id,"dest_path":path,"overwrite":true,"approval_token":"approved"});
        assert!(document(&registry, &args).is_err());
        assert_eq!(fs::read(temp.path().join(path)).unwrap(), contents);
        let nested = registry.workspace.roots[0].join("nested");
        fs::create_dir(&nested).unwrap();
        registry.workspace.roots.push(nested.clone());
        std::os::unix::fs::symlink(".inkscape-mcp", temp.path().join("alias")).unwrap();
        for dest in ["nested/.inkscape-mcp/new/a.svg", "alias/new/a.svg"] {
            assert!(document(&registry, &json!({"doc_id":id,"dest_path":dest})).is_err());
        }
        assert!(!nested.join(".inkscape-mcp").exists());
        assert!(!temp.path().join(".inkscape-mcp/new").exists());
        document(
            &registry,
            &json!({"doc_id":id,"dest_path":"ordinary/.inkscape-mcp/final.svg"}),
        )
        .unwrap();
    }

    #[test]
    fn rollback_preserves_another_writers_destination() {
        for overwrite in [false, true] {
            let (temp, registry, id) = fixture();
            let path = temp.path().join("out.svg");
            if overwrite {
                fs::write(&path, b"old").unwrap();
            }
            let other = temp.path().join("other.svg");
            // Verify identity even if a replacement contains identical bytes.
            let external = if overwrite {
                registry.working_bytes(&id).unwrap()
            } else {
                b"other writer".to_vec()
            };
            fs::write(&other, &external).unwrap();
            let dest = path.clone();
            AFTER_SAVE.with(|hook| {
                *hook.borrow_mut() = Some(Box::new(move || {
                    fs::rename(other, dest).unwrap();
                }))
            });
            let args = json!({"doc_id":id,"dest_path":"out.svg","overwrite":overwrite,"approval_token":"approved"});
            assert!(document(&registry, &args).unwrap_err().contains("recovery"));
            assert_eq!(fs::read(path).unwrap(), external);
        }
    }

    #[test]
    fn failed_record_sync_after_rename_discards_visible_intent_or_application() {
        for initial in [true, false] {
            let (temp, registry, id) = fixture();
            if initial {
                FAIL_RECORD_SYNC.set(true);
            } else {
                AFTER_SAVE.with(|hook| {
                    *hook.borrow_mut() = Some(Box::new(|| FAIL_RECORD_SYNC.set(true)))
                });
            }
            let args = json!({"doc_id":id, "dest_path":"out.svg"});
            assert_eq!(
                document(&registry, &args).unwrap_err(),
                "directory sync failed"
            );
            assert!(!temp.path().join("out.svg").exists());
            let operations = temp
                .path()
                .join(registry.entries[&id].directory())
                .join("operations");
            let record = only_record(&operations);
            assert_eq!(record["status"], "discarded");
            assert_eq!(record["artifacts"], json!([]));
            document(&registry, &args).unwrap();
        }
    }

    fn only_record(directory: &Path) -> Value {
        let mut files = fs::read_dir(directory).unwrap();
        let path = files.next().unwrap().unwrap().path();
        assert!(files.next().is_none());
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    }

    #[test]
    fn unreachable_audit_after_publication_reports_the_unconfirmed_operation() {
        for (overwrite, replaced) in [(false, false), (true, false), (true, true)] {
            let (temp, registry, id) = fixture();
            let path = temp.path().join("out.svg");
            if overwrite {
                fs::write(&path, b"old").unwrap();
            }
            let operations = temp
                .path()
                .join(registry.entries[&id].directory())
                .join("operations");
            let blocked = operations.clone();
            let saved = path.clone();
            AFTER_SAVE.with(|hook| {
                *hook.borrow_mut() = Some(Box::new(move || {
                    fs::rename(&blocked, blocked.with_extension("retained")).unwrap();
                    fs::write(blocked, b"unavailable").unwrap();
                    if replaced {
                        fs::write(saved, b"external").unwrap();
                    }
                }))
            });
            let args = json!({"doc_id":id,"dest_path":"out.svg","overwrite":overwrite,"approval_token":"approved"});
            let error = document(&registry, &args).unwrap_err();
            if replaced {
                assert_eq!(fs::read(&path).unwrap(), b"external");
            } else if overwrite {
                assert_eq!(fs::read(&path).unwrap(), b"old");
            } else {
                assert!(!path.exists());
            }
            fs::remove_file(&operations).unwrap();
            fs::rename(operations.with_extension("retained"), &operations).unwrap();
            let record = only_record(&operations);
            assert_eq!(record["status"], "proposed");
            let operation = record["operation_id"].as_str().unwrap();
            assert!(
                error.contains(&format!("inspect Operation Record {operation}")),
                "{error}"
            );
            assert_eq!(error.contains("destination recovery"), replaced);
        }
    }

    #[test]
    fn changed_working_head_rolls_back_our_destination_and_can_retry() {
        for overwrite in [false, true] {
            let (temp, registry, id) = fixture();
            let path = temp.path().join("out.svg");
            if overwrite {
                fs::write(&path, b"old").unwrap();
            }
            let working = temp.path().join(registry.entries[&id].working());
            AFTER_SAVE.with(|hook| {
                *hook.borrow_mut() = Some(Box::new(move || fs::write(working, b"<svg/>").unwrap()))
            });
            let args = json!({"doc_id":id,"dest_path":"out.svg","overwrite":overwrite,"approval_token":"approved"});
            assert!(
                document(&registry, &args)
                    .unwrap_err()
                    .contains("working SVG changed")
            );
            if overwrite {
                assert_eq!(fs::read(&path).unwrap(), b"old");
            } else {
                assert!(!path.exists());
            }
            let operations = temp
                .path()
                .join(registry.entries[&id].directory())
                .join("operations");
            let record = only_record(&operations);
            assert_eq!(record["status"], "discarded");
            document(&registry, &args).unwrap();
            assert_eq!(fs::read(path).unwrap(), b"<svg/>");
        }
    }

    #[test]
    fn vector_guard_refuses_before_destination_and_record_writes() {
        for body in [
            "<image href='data:image/png;base64,YQ=='/>",
            "<image href='linked.png'/>",
            "<defs><image id='r' href='data:image/png;base64,YQ=='/></defs><use href='#r'/>",
        ] {
            let temp = tempfile::tempdir().unwrap();
            let source =
                format!("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 10'>{body}</svg>");
            std::fs::write(temp.path().join("source.svg"), &source).unwrap();
            let mut registry = Registry {
                workspace: Workspace {
                    roots: vec![temp.path().canonicalize().unwrap()],
                    max_input: 100000,
                    max_output: 100000,
                },
                entries: indexmap::IndexMap::new(),
            };
            let id = registry.open(&json!({"path":"source.svg"})).unwrap()["doc_id"]
                .as_str()
                .unwrap()
                .to_owned();
            std::fs::write(temp.path().join("existing.svg"), b"preserve").unwrap();
            for args in [
                json!({"doc_id":id,"dest_path":"new/final.svg","vector_only":true}),
                json!({"doc_id":id,"dest_path":"existing.svg","vector_only":true,"overwrite":true,"approval_token":"approved"}),
            ] {
                assert!(document(&registry, &args).is_err());
            }
            assert!(!temp.path().join("new").exists());
            assert_eq!(
                std::fs::read(temp.path().join("existing.svg")).unwrap(),
                b"preserve"
            );
            let entry = &registry.entries[&id];
            assert_eq!(
                std::fs::read(temp.path().join(entry.working())).unwrap(),
                source.as_bytes()
            );
            assert_eq!(
                std::fs::read_dir(temp.path().join(entry.directory()).join("operations"))
                    .unwrap()
                    .count(),
                0
            );
            document(&registry, &json!({"doc_id":id,"dest_path":"allowed.svg"})).unwrap();
        }
    }
    #[test]
    fn save_preserves_original_and_refuses_links_and_escapes() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().join("workspace");
        std::fs::create_dir(&root).unwrap();
        let outside = temporary.path().join("outside");
        std::fs::create_dir(&outside).unwrap();
        let workspace = Workspace {
            roots: vec![root.canonicalize().unwrap()],
            max_input: 100000,
            max_output: 100000,
        };
        let source = br#"<svg viewBox="0 0 20 20"><rect id="r" fill="red"/></svg>"#;
        workspace
            .write_new(0, Path::new("source.svg"), source)
            .unwrap();
        let mut registry = Registry {
            workspace,
            entries: indexmap::IndexMap::new(),
        };
        let id = registry.open(&json!({"path":"source.svg"})).unwrap()["doc_id"]
            .as_str()
            .unwrap()
            .to_owned();
        style::apply(
            &registry,
            "set_fill",
            &json!({"doc_id":id,"object_ids":["r"],"color":"blue"}),
        )
        .unwrap();
        let save = document(&registry, &json!({"doc_id":id,"dest_path":"out/final.svg"})).unwrap();
        assert_eq!(save["overwritten"], false);
        assert_eq!(save["pre_validation"]["ok"], true);
        let saved = std::fs::read(root.join("out/final.svg")).unwrap();
        assert_eq!(
            saved,
            registry
                .workspace
                .read(0, &registry.entries[&id].working(), 100000)
                .unwrap()
        );
        for dest in ["source.svg", "../outside/new/final.svg"] {
            assert!(
                document(
                    &registry,
                    &json!({"doc_id":id,"dest_path":dest,"overwrite":true,"approval_token":"yes"})
                )
                .is_err()
            );
        }
        std::os::unix::fs::symlink(
            outside.join("never-created.svg"),
            root.join("outside-link.svg"),
        )
        .unwrap();
        assert!(document(&registry,&json!({"doc_id":id,"dest_path":"outside-link.svg","overwrite":true,"approval_token":"yes"})).is_err());
        assert!(!outside.join("never-created.svg").exists());
        assert!(!outside.join("new").exists());
        assert!(
            document(
                &registry,
                &json!({"doc_id":id,"dest_path":"invalid/new.svg","overwrite":"wrong"})
            )
            .is_err()
        );
        assert!(!root.join("invalid").exists());
        // Atomic destination replacement preserves a managed source even if a
        // previously unrelated destination is a hard link to its inode.
        std::fs::hard_link(root.join("source.svg"), root.join("hard-link.svg")).unwrap();
        document(&registry,&json!({"doc_id":id,"dest_path":"hard-link.svg","overwrite":true,"approval_token":"yes"})).unwrap();
        assert_eq!(std::fs::read(root.join("source.svg")).unwrap(), source);
        assert_eq!(std::fs::read(root.join("hard-link.svg")).unwrap(), saved);
        assert_eq!(
            registry
                .workspace
                .read(
                    0,
                    &registry.entries[&id].directory().join("original.svg"),
                    100000
                )
                .unwrap(),
            source
        );
        let (_, path) = registry
            .workspace
            .resolve_output("raced/out.svg", None)
            .unwrap();
        std::fs::rename(root.join("raced"), root.join("raced-old")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("raced")).unwrap();
        assert!(
            registry
                .workspace
                .write_new(0, &path, b"must not escape")
                .is_err()
        );
        assert!(!outside.join("out.svg").exists());
    }
}
