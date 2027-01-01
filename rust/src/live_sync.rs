//! Live snapshot capture as a new headless document with shared snapshot/audit machinery.
use crate::{
    document::{DocumentSource, Entry, Registry, verify_directory},
    live::Live,
    transaction,
};
use serde_json::{Value, json};
use std::{ffi::CString, os::fd::AsRawFd};
pub fn sync(live: &mut Live, registry: &mut Registry, args: &Value) -> Result<Value, String> {
    let destination = args["dest_path"]
        .as_str()
        .ok_or("dest_path must be a string")?;
    let (root, relative) = registry
        .workspace
        .resolve_output(destination, None)
        .map_err(|message| {
            if message.starts_with("path rejected: outside workspace;") {
                "path rejected: outside workspace".to_owned()
            } else {
                message
            }
        })?;
    if registry.workspace.file_kind(root, &relative)?.is_some() {
        return Err("destination already exists; live sync never overwrites".into());
    }
    let transport = live
        .session
        .require_transport()
        .map_err(|e| e.public_message().to_string())?;
    let name = transport.name().to_owned();
    let svg = transport.document_svg().map_err(|error| {
        // Source ProtocolError is not a LiveError and escapes this wrapper.
        crate::live_events::protocol_message(&error)
            .map(|message| format!("Error calling tool 'live_sync_to_workspace': {message}"))
            .unwrap_or_else(|| "could not read the live document".into())
    })?;
    if svg.len() > registry.workspace.max_input {
        return Err("live document exceeds the configured size limit".into());
    }
    let entry = Entry::new(root, DocumentSource::LiveCapture(relative));
    publish(registry, &entry, destination, &name, svg.as_bytes())
}

fn publish(
    registry: &mut Registry,
    entry: &Entry,
    destination: &str,
    transport: &str,
    bytes: &[u8],
) -> Result<Value, String> {
    transaction::policy("medium", None)?;
    let DocumentSource::LiveCapture(path) = &entry.source else {
        return Err("invalid sync destination".into());
    };
    let saved = path.to_str().ok_or("invalid sync destination")?;
    // Acquire the document lock before creating the user's exclusive output.
    // A busy refusal must leave the same destination available for retry.
    let workspace = &registry.workspace;
    let directory = entry.directory();
    let parent_path = directory.parent().ok_or("invalid document directory")?;
    let name = CString::new(
        directory
            .file_name()
            .ok_or("invalid document directory")?
            .as_encoded_bytes(),
    )
    .map_err(|_| "invalid document directory")?;
    workspace.ensure_directory(entry.root, parent_path)?;
    let parent = workspace.directory_file(entry.root, parent_path)?;
    // SAFETY: pinned no-follow parent and a single generated document basename.
    let created = unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700) } == 0;
    if !created && std::io::Error::last_os_error().kind() != std::io::ErrorKind::AlreadyExists {
        return Err("could not create workspace directory".into());
    }
    let lock = entry.lock(workspace)?;
    if let Err(error) = workspace.atomic_create(entry.root, path, bytes) {
        if created
            && let Ok(current) = workspace.directory_file(entry.root, parent_path)
            && verify_directory(&parent, &current).is_ok()
            && lock.verify(workspace).is_ok()
        {
            // SAFETY: same pinned parent and verified locked directory. No recursion,
            // and AT_REMOVEDIR refuses nonempty directories, links and regular files.
            unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), libc::AT_REMOVEDIR) };
        }
        return Err(if error == "destination already exists" {
            "destination already exists; live sync never overwrites".into()
        } else {
            "failed to write the synced document".into()
        });
    }
    lock.verify(workspace)?;
    registry
        .seed_entry(entry, bytes)
        .map_err(|_| "synced document could not be registered")?;
    let mut record = transaction::record(
        &entry.id,
        "live_sync_to_workspace",
        "medium",
        json!({"dest_path":destination,"transport":transport}),
        true,
    );
    transaction::persist(registry, entry, &record)?;
    let snapshot = transaction::snapshot_locked(
        registry,
        &lock,
        Some("live sync"),
        record["operation_id"].as_str(),
    )?;
    record["snapshot_id"] = snapshot["snapshot_id"].clone();
    lock.verify(&registry.workspace)?;
    record["artifacts"] = json!([saved]);
    record["status"] = json!("applied");
    record["updated_at"] = json!(transaction::now());
    transaction::persist(registry, entry, &record)?;
    Ok(
        json!({"doc_id":entry.id,"saved_path":saved,"operation_id":record["operation_id"],"snapshot_id":snapshot["snapshot_id"],"size_bytes":bytes.len()}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::Workspace;

    fn fixture() -> (tempfile::TempDir, Registry) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let registry = Registry {
            workspace: Workspace {
                roots: vec![root],
                max_input: 65536,
                max_output: 65536,
            },
            entries: indexmap::IndexMap::new(),
        };
        (dir, registry)
    }

    #[test]
    fn reload_uses_the_published_capture_even_when_named_document_svg() {
        let (dir, mut registry) = fixture();
        let entry = Entry::new(0, DocumentSource::LiveCapture("document.svg".into()));
        let synced = publish(&mut registry, &entry, "document.svg", "fixture", b"<svg/>").unwrap();
        let source = dir.path().join("document.svg");
        let updated = b"<svg><rect/></svg>";
        std::fs::write(&source, updated).unwrap();
        registry.reload(&synced).unwrap();
        assert_eq!(
            std::fs::read(dir.path().join(entry.working())).unwrap(),
            updated
        );
        assert_eq!(std::fs::read(source).unwrap(), updated);
    }

    #[test]
    fn losing_sync_publication_leaves_only_the_winners_document() {
        let (_dir, mut winner) = fixture();
        let mut loser = winner.clone();
        let root = winner.workspace.roots[0].clone();
        let first = Entry::new(0, DocumentSource::LiveCapture("sync.svg".into()));
        let second = Entry::new(0, first.source.clone());
        // Both sessions finished checking the destination before either published.
        publish(&mut winner, &first, "sync.svg", "fixture", b"<svg/>").unwrap();
        let index = root.join(".inkscape-mcp/registry.json");
        let before = std::fs::read(&index).unwrap();
        let lose = |registry: &mut Registry| {
            publish(
                registry,
                &second,
                "sync.svg",
                "fixture",
                b"<svg id='loser'/>",
            )
        };
        assert!(lose(&mut loser).unwrap_err().contains("already exists"));
        assert!(!root.join(second.directory()).exists());
        // A directory owned by an earlier attempt stays in place even if empty.
        std::fs::create_dir(root.join(second.directory())).unwrap();
        assert!(lose(&mut loser).unwrap_err().contains("already exists"));
        assert!(root.join(second.directory()).is_dir());
        assert!(loser.entries.is_empty());
        assert_eq!(std::fs::read(index).unwrap(), before);
        assert_eq!(
            std::fs::read(root.join(first.working())).unwrap(),
            b"<svg/>"
        );
        assert_eq!(std::fs::read(root.join("sync.svg")).unwrap(), b"<svg/>");
    }

    #[test]
    fn busy_document_refuses_before_sync_output_then_retries() {
        let (_dir, mut registry) = fixture();
        let root = registry.workspace.roots[0].clone();
        let entry = Entry::new(0, DocumentSource::LiveCapture("sync.svg".into()));
        registry
            .workspace
            .ensure_directory(0, &entry.directory())
            .unwrap();
        let held = entry.lock(&registry.workspace).unwrap();
        let sync =
            |registry: &mut Registry| publish(registry, &entry, "sync.svg", "fixture", b"<svg/>");
        assert_eq!(sync(&mut registry).unwrap_err(), "document is busy; retry");
        assert!(!root.join("sync.svg").exists());
        assert!(!root.join(".inkscape-mcp/registry.json").exists());
        assert!(registry.entries.is_empty());
        drop(held);
        let result = sync(&mut registry).unwrap();
        assert_eq!(std::fs::read(root.join("sync.svg")).unwrap(), b"<svg/>");
        assert_eq!(result["doc_id"], entry.id);
        let snapshots = transaction::list_snapshots(&registry, &entry).unwrap();
        assert_eq!(snapshots.len(), 1);
        assert_eq!(snapshots[0]["snapshot_id"], result["snapshot_id"]);
    }
}
