//! Shared edit transaction: policy, staged DOM, no-op, snapshots, preview and audit.

use crate::{
    document::{DocumentLock, Entry, Registry},
    preview, xml,
};
use libxml::tree::Document;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;

// Deterministic filesystem failure injection exists only in the test executable.
// Release builds have no hook, environment switch or executable callback surface.
#[cfg(test)]
thread_local! {
    static AFTER_WORKING_TEST: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
}
#[cfg(test)]
fn after_working_test() {
    AFTER_WORKING_TEST.with(|hook| {
        if let Some(action) = hook.borrow_mut().take() {
            action();
        }
    });
}

pub fn token(prefix: &str) -> String {
    format!(
        "{prefix}{}",
        &uuid::Uuid::new_v4().simple().to_string()[..8]
    )
}

pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Micros, false)
}

fn record_path(entry: &Entry, operation: &str) -> std::path::PathBuf {
    entry
        .directory()
        .join("operations")
        .join(format!("{operation}.json"))
}

pub(crate) const RECORD_BYTES: usize = 4 * 1024 * 1024;

pub fn persist(registry: &Registry, entry: &Entry, record: &Value) -> Result<(), String> {
    let operation = record["operation_id"]
        .as_str()
        .ok_or("invalid operation record")?;
    let bytes =
        serde_json::to_vec_pretty(record).map_err(|_| "operation record serialization failed")?;
    if bytes.len() > RECORD_BYTES {
        return Err("operation record exceeds recovery limit".into());
    }
    registry
        .workspace
        .atomic_write(entry.root, &record_path(entry, operation), &bytes)
}

pub fn record(id: &str, tool: &str, risk: &str, params: Value, approved: bool) -> Value {
    let timestamp = now();
    json!({"operation_id":token("op_"),"doc_id":id,"tool":tool,"risk_class":risk,
        "params":params,"policy_decision":{"risk_class":risk,"permitted":true,
            "approval_required":risk=="high","approved":approved},
        "invocation":null,"snapshot_id":null,"artifacts":[],"previews":{},"logs":[],
        "status":"proposed","created_at":timestamp,"updated_at":timestamp})
}

pub fn policy(risk: &str, approval: Option<&str>) -> Result<(), String> {
    // Client-confirmation marker only. Authenticating user approval and binding
    // it to this operation is the client's responsibility, not this string check.
    match risk {
        "restricted" => Err("restricted operations are not permitted".into()),
        "high"
            if !approval.is_some_and(|token| {
                !token
                    .trim_matches(|c: char| c.is_whitespace() || matches!(c, '\u{1c}'..='\u{1f}'))
                    .is_empty()
            }) =>
        {
            Err("high-risk operation requires explicit approval".into())
        }
        "low" | "medium" | "high" => Ok(()),
        _ => Err("invalid operation risk class".into()),
    }
}

pub(crate) const SNAPSHOT_INDEX_LIMIT: usize = 10_000;

pub(crate) fn encode_snapshots(snapshots: &[Value], limit: usize) -> Result<Vec<u8>, String> {
    #[derive(serde::Serialize)]
    struct Index<'a> {
        snapshots: &'a [Value],
    }
    let encoded = serde_json::to_vec(&Index { snapshots })
        .map_err(|_| "snapshot index serialization failed")?;
    if encoded.len() > limit {
        return Err("snapshot index exceeds output limit; prune snapshots first".into());
    }
    Ok(encoded)
}

fn read_snapshot_index(
    registry: &Registry,
    entry: &Entry,
) -> Result<(Vec<Value>, Option<Vec<u8>>), String> {
    let path = entry.directory().join("snapshots/index.json");
    let bytes =
        registry
            .workspace
            .read_optional(entry.root, &path, registry.workspace.max_output)?;
    let index = match &bytes {
        Some(data) => {
            // Struct deserialization also accepts positional arrays. Preserve
            // the on-disk requirement for a named snapshots field.
            let mut value: Value =
                serde_json::from_slice(data).map_err(|_| "snapshot index could not be parsed")?;
            let snapshots = value
                .get_mut("snapshots")
                .and_then(Value::as_array_mut)
                .ok_or("snapshot index could not be parsed")?;
            std::mem::take(snapshots)
        }
        None => Vec::new(),
    };
    Ok((index, bytes))
}

pub fn list_snapshots(registry: &Registry, entry: &Entry) -> Result<Vec<Value>, String> {
    Ok(read_snapshot_index(registry, entry)?.0)
}

pub fn snapshot(
    registry: &Registry,
    entry: &Entry,
    label: Option<&str>,
    operation: Option<&str>,
) -> Result<Value, String> {
    let lock = entry.lock(&registry.workspace)?;
    crate::recovery::recover_document(registry, &lock)?;
    snapshot_locked(registry, &lock, label, operation)
}

pub(crate) fn snapshot_locked(
    registry: &Registry,
    lock: &DocumentLock<'_>,
    label: Option<&str>,
    operation: Option<&str>,
) -> Result<Value, String> {
    let entry = lock.entry;
    lock.verify(&registry.workspace)?;
    let bytes =
        registry
            .workspace
            .read(entry.root, &entry.working(), registry.workspace.max_input)?;
    let plan = prepare_snapshot(registry, entry, label, operation, bytes.len())?;
    publish_snapshot(registry, lock, plan, &bytes)
}

struct SnapshotPlan {
    info: Value,
    path: std::path::PathBuf,
    old_index: Option<Vec<u8>>,
    encoded: Vec<u8>,
}

fn prepare_snapshot(
    registry: &Registry,
    entry: &Entry,
    label: Option<&str>,
    operation: Option<&str>,
    size: usize,
) -> Result<SnapshotPlan, String> {
    if operation.is_some_and(|id| !valid_id(id, "op_")) {
        return Err("invalid operation id".into());
    }
    if label.is_some_and(|label| label.chars().count() > 256) {
        return Err("snapshot label too long".into());
    }
    // Parse the same bytes that rollback would restore. Never publish an
    // index that a subsequent read or explicit retention pass cannot consume.
    let (mut next, old_index) = read_snapshot_index(registry, entry)?;
    if next.len() >= SNAPSHOT_INDEX_LIMIT {
        return Err("snapshot entry limit reached; prune snapshots first".into());
    }
    let sequence = next
        .iter()
        .filter_map(|snapshot| snapshot["seq"].as_u64())
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .filter(|n| *n <= i64::MAX as u64)
        .ok_or("snapshot sequence exceeds limit")?;
    let id = token("snap_");
    let filename = format!(
        "{sequence:04}-{}-{}.svg",
        operation.unwrap_or(&id),
        chrono::Utc::now().format("%Y%m%dT%H%M%SZ")
    );
    let info = json!({"snapshot_id":id,"seq":sequence,"file":filename,"created_at":now(),
        "label":label,"operation_id":operation,"size_bytes":size});
    let path = entry.directory().join("snapshots").join(&filename);
    next.push(info.clone());
    let encoded = encode_snapshots(&next, registry.workspace.max_output)?;
    Ok(SnapshotPlan {
        info,
        path,
        old_index,
        encoded,
    })
}

fn publish_snapshot(
    registry: &Registry,
    lock: &DocumentLock<'_>,
    plan: SnapshotPlan,
    bytes: &[u8],
) -> Result<Value, String> {
    use crate::workspace::PublishError;
    let entry = lock.entry;
    let ws = &registry.workspace;
    lock.verify(ws)?;
    let SnapshotPlan {
        info,
        path,
        old_index,
        encoded,
    } = plan;
    let index = entry.directory().join("snapshots/index.json");
    let svg = ws.write_new_tracked(entry.root, &path, bytes)?;
    let owned = svg.metadata().map_err(|_| "snapshot unavailable")?;
    // A legacy server can prune while either file is being staged. Check after
    // both writes, as close to rename as possible. Only cooperating writers lock.
    let verify_index = |expected: Option<&[u8]>| {
        if ws
            .read_optional(entry.root, &index, ws.max_output)?
            .as_deref()
            != expected
        {
            return Err("snapshot index changed during staging; retry the edit".into());
        }
        lock.verify(ws)
    };
    let error = match ws.atomic_write_checked(entry.root, &index, &encoded, || {
        ws.check_written(entry.root, &path, &owned, false)?;
        verify_index(old_index.as_deref())
    }) {
        Ok(()) => return Ok(info),
        Err(PublishError::BeforeRename(error)) => error,
        Err(PublishError::DirectorySync(published)) => {
            // Roll back only our own rename. If the index changed again, keep
            // both files rather than overwriting the other writer's update.
            let verify = |remove| {
                verify_index(Some(&encoded))?;
                let meta = published.metadata().map_err(|_| "index unavailable")?;
                ws.check_written(entry.root, &index, &meta, remove)
            };
            let restored = match old_index {
                Some(previous) => ws
                    .atomic_write_checked(entry.root, &index, &previous, || verify(false))
                    .is_ok(),
                None => verify(true).is_ok(),
            };
            if !restored {
                return Err(
                    "snapshot index persistence failed; snapshot bytes retained for recovery"
                        .into(),
                );
            }
            "directory sync failed".into()
        }
    };
    // Refuse cleanup if a replacement index could still refer to this name.
    if let Some(name) = info["file"].as_str()
        && list_snapshots(registry, entry).is_ok_and(|rows| {
            rows.iter().all(|row| {
                row["file"]
                    .as_str()
                    .is_some_and(|file| !file.eq_ignore_ascii_case(name))
            })
        })
        && lock.verify(ws).is_ok()
    {
        let _ = ws.check_written(entry.root, &path, &owned, true);
    }
    Err(error)
}

/// Staged operations that can run a fixed CLI retain the pre-dispatch audit gate.
pub fn apply<F>(
    registry: &Registry,
    id: &str,
    tool: &str,
    params: Value,
    risk: &str,
    approval: Option<&str>,
    mutate: F,
) -> Result<Value, String>
where
    F: FnOnce(&mut Document) -> Result<String, String>,
{
    apply_with_mode::<true, F>(registry, id, tool, params, risk, approval, mutate)
}

/// Pure in-memory DOM staging can decide no-op before any new audit write.
/// Callers must not dispatch a CLI or publish files from their callback.
pub fn apply_dom<F>(
    registry: &Registry,
    id: &str,
    tool: &str,
    params: Value,
    risk: &str,
    approval: Option<&str>,
    mutate: F,
) -> Result<Value, String>
where
    F: FnOnce(&mut Document) -> Result<String, String>,
{
    apply_with_mode::<false, F>(registry, id, tool, params, risk, approval, mutate)
}

fn apply_with_mode<const PRE_AUDIT: bool, F>(
    registry: &Registry,
    id: &str,
    tool: &str,
    params: Value,
    risk: &str,
    approval: Option<&str>,
    mutate: F,
) -> Result<Value, String>
where
    F: FnOnce(&mut Document) -> Result<String, String>,
{
    policy(risk, approval)?;
    let entry = registry.entries.get(id).ok_or("document id not found")?;
    let lock = entry.lock(&registry.workspace)?;
    crate::recovery::recover_document(registry, &lock)?;
    let mut record = record(id, tool, risk, params, true);
    let operation = record["operation_id"].as_str().unwrap().to_owned();
    let label = format!("pre-{tool}");
    let bytes = registry
        .workspace
        .read(entry.root, &entry.working(), registry.workspace.max_input)
        .inspect_err(|_| {
            let _ = persist(registry, entry, &record);
        })?;
    // Commands that can dispatch a renderer need durable intent before dispatch.
    // For pure DOM changes, keep the no-op path independent of snapshot capacity.
    let prepare = || prepare_snapshot(registry, entry, Some(&label), Some(&operation), bytes.len());
    let prepared = if PRE_AUDIT {
        let plan = prepare()?;
        persist(registry, entry, &record)?;
        Some(plan)
    } else {
        registry
            .workspace
            .directory_file(entry.root, &entry.directory().join("operations"))?;
        None
    };
    let mut document = xml::parse(&bytes, registry.workspace.max_input).inspect_err(|_| {
        if !PRE_AUDIT {
            let _ = persist(registry, entry, &record);
        }
    })?;
    let before = xml::serialize(&document);
    let mutation = mutate(&mut document);
    lock.verify(&registry.workspace)?;
    let summary = match mutation {
        Ok(summary) => summary,
        Err(error) => {
            record["status"] = json!("discarded");
            record["updated_at"] = json!(now());
            let _ = persist(registry, entry, &record);
            return Err(error);
        }
    };
    let after = xml::serialize(&document);
    if before == after {
        if PRE_AUDIT {
            registry
                .workspace
                .remove_file(entry.root, &record_path(entry, &operation))?;
        }
        return Ok(
            json!({"doc_id":id,"operation_id":"","snapshot_id":"","changed":false,
            "summary":format!("no change: {summary}"),"preview_before":null,"preview_after":null}),
        );
    }
    if after.len() > registry.workspace.max_input || after.is_empty() {
        record["status"] = json!("discarded");
        record["updated_at"] = json!(now());
        let _ = persist(registry, entry, &record);
        return Err("input file exceeds the configured size limit".into());
    }
    // Parse staged bytes before any document mutation; malformed serializer output fails closed.
    xml::parse(&after, registry.workspace.max_input).inspect_err(|_| {
        if !PRE_AUDIT {
            let _ = persist(registry, entry, &record);
        }
    })?;
    let plan = match prepared {
        Some(plan) => plan,
        None => {
            let plan = prepare()?;
            persist(registry, entry, &record)?;
            plan
        }
    };
    let pre = publish_snapshot(registry, &lock, plan, &bytes)?;
    let preview_before =
        preview::operation_preview(&registry.workspace, &lock, &operation, "before", &bytes);
    // A failed render is optional. Losing the document during the render is fatal.
    lock.verify(&registry.workspace)?;
    // Publish the recovery link and journal before replacing the head. A crash
    // can then be distinguished from a completed edit without guessing.
    record["snapshot_id"] = pre["snapshot_id"].clone();
    record["updated_at"] = json!(now());
    persist(registry, entry, &record)?;
    let journal = crate::recovery::prepare(registry, &lock, &record, &bytes, &after)?;
    lock.verify(&registry.workspace)?;
    if let Err(error) = registry
        .workspace
        .atomic_write(entry.root, &entry.working(), &after)
    {
        // A failed post-rename sync can report an error after replacement. Always restore bytes.
        lock.verify(&registry.workspace)?;
        let rollback = registry
            .workspace
            .atomic_write(entry.root, &entry.working(), &bytes);
        record["status"] = json!("discarded");
        record["snapshot_id"] = pre["snapshot_id"].clone();
        record["updated_at"] = json!(now());
        let _ = persist(registry, entry, &record);
        return Err(if rollback.is_ok() {
            error
        } else {
            "edit persistence failed; restore the recorded snapshot before retrying".into()
        });
    }
    #[cfg(test)]
    after_working_test();
    lock.verify(&registry.workspace)?;
    let preview_after =
        preview::operation_preview(&registry.workspace, &lock, &operation, "after", &after);
    journal.verify_publication(registry, &lock)?;
    record["snapshot_id"] = pre["snapshot_id"].clone();
    record["status"] = json!("applied");
    record["updated_at"] = json!(now());
    // Only the private Operation Record stores retention digests. MCP still
    // returns the published relative paths (or null if rendering failed).
    let mut attach = |phase: &str, published: preview::PublishedPreview| {
        record["previews"][phase] = json!(published.path);
        record["preview_sha256"][phase] = json!(published.sha256);
        published.path
    };
    let preview_before = preview_before.map(|png| attach("before", png));
    let preview_after = preview_after.map(|png| attach("after", png));
    if persist(registry, entry, &record).is_err() {
        journal.verify_publication(registry, &lock)?;
        let rollback = registry
            .workspace
            .atomic_write(entry.root, &entry.working(), &bytes);
        record["status"] = json!("discarded");
        let _ = persist(registry, entry, &record);
        return Err(if rollback.is_ok() {
            "operation record could not be persisted; edit rolled back".into()
        } else {
            "edit persistence failed; restore the recorded snapshot before retrying".into()
        });
    }
    // A durable applied record commits the edit; a failed journal cleanup is
    // harmless and is retried at the next explicit startup maintenance pass.
    let _ = crate::recovery::finish(registry, &lock, &operation);
    Ok(
        json!({"doc_id":id,"operation_id":operation,"snapshot_id":pre["snapshot_id"],
        "changed":true,"summary":summary,"preview_before":preview_before,"preview_after":preview_after}),
    )
}

pub(crate) fn snapshot_source(
    registry: &Registry,
    entry: &Entry,
    snapshot_id: &str,
) -> Result<std::path::PathBuf, String> {
    if !valid_id(snapshot_id, "snap_") {
        return Err("snapshot not found".into());
    }
    let snapshots = list_snapshots(registry, entry)?;
    let target = snapshots
        .iter()
        .find(|snapshot| snapshot["snapshot_id"].as_str() == Some(snapshot_id))
        .ok_or("snapshot not found")?;
    let filename = target["file"].as_str().ok_or("snapshot not found")?;
    if Path::new(filename).components().count() != 1
        || !matches!(
            Path::new(filename).components().next(),
            Some(std::path::Component::Normal(_))
        )
    {
        return Err("snapshot not found".into());
    }
    Ok(entry.directory().join("snapshots").join(filename))
}

pub fn restore(registry: &Registry, id: &str, snapshot_id: &str) -> Result<Value, String> {
    let entry = registry.entries.get(id).ok_or("document id not found")?;
    let lock = entry.lock(&registry.workspace)?;
    crate::recovery::recover_document(registry, &lock)?;
    let source = snapshot_source(registry, entry, snapshot_id)?;
    let bytes = registry
        .workspace
        .read(entry.root, &source, registry.workspace.max_input)?;
    let before =
        registry
            .workspace
            .read(entry.root, &entry.working(), registry.workspace.max_input)?;
    let mut record = record(
        id,
        "restore_snapshot",
        "medium",
        json!({"snapshot_id":snapshot_id}),
        true,
    );
    let operation = record["operation_id"].as_str().unwrap().to_owned();
    let plan = prepare_snapshot(
        registry,
        entry,
        Some(&format!("pre-restore before {snapshot_id}")),
        Some(&operation),
        before.len(),
    )?;
    persist(registry, entry, &record)?;
    let pre = publish_snapshot(registry, &lock, plan, &before)?;
    record["snapshot_id"] = pre["snapshot_id"].clone();
    record["updated_at"] = json!(now());
    persist(registry, entry, &record)?;
    let journal = crate::recovery::prepare(registry, &lock, &record, &before, &bytes)?;
    lock.verify(&registry.workspace)?;
    if let Err(error) = registry
        .workspace
        .atomic_write(entry.root, &entry.working(), &bytes)
    {
        lock.verify(&registry.workspace)?;
        let rollback = registry
            .workspace
            .atomic_write(entry.root, &entry.working(), &before);
        record["status"] = json!("discarded");
        record["updated_at"] = json!(now());
        let _ = persist(registry, entry, &record);
        return Err(if rollback.is_ok() {
            error
        } else {
            "restore persistence failed; restore the recorded snapshot before retrying".into()
        });
    }
    #[cfg(test)]
    after_working_test();
    journal.verify_publication(registry, &lock)?;
    record["status"] = json!("applied");
    record["updated_at"] = json!(now());
    if persist(registry, entry, &record).is_err() {
        journal.verify_publication(registry, &lock)?;
        let rollback = registry
            .workspace
            .atomic_write(entry.root, &entry.working(), &before);
        record["status"] = json!("discarded");
        record["updated_at"] = json!(now());
        let _ = persist(registry, entry, &record);
        return Err(if rollback.is_ok() {
            "operation record could not be persisted; restore rolled back".into()
        } else {
            "restore persistence failed; restore the recorded snapshot before retrying".into()
        });
    }
    let _ = crate::recovery::finish(registry, &lock, &operation);
    Ok(
        json!({"doc_id":id,"restored_from":snapshot_id,"operation_id":operation,
        "pre_restore_snapshot_id":pre["snapshot_id"],"restored_sha256":format!("{:x}", Sha256::digest(&bytes)),
        "restored_size_bytes":bytes.len()}),
    )
}

pub(crate) fn valid_id(id: &str, prefix: &str) -> bool {
    id.strip_prefix(prefix).is_some_and(|hex| {
        hex.len() == 8
            && hex
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{batch, style, workspace::Workspace};

    #[test]
    #[ignore = "run by startup_skips_in_flight_edit_and_restore in an owned process"]
    fn child_startup_sweep() {
        let Some(root) = std::env::var_os("IMCP_TEST_SWEEP_ROOT") else {
            return;
        };
        let other = Registry {
            workspace: Workspace {
                roots: vec![root.into()],
                max_input: 52428800,
                max_output: 104857600,
            },
            entries: indexmap::IndexMap::new(),
        };
        let summary = crate::retention::sweep(&other);
        assert_eq!(summary["failures"], 0);
        assert_eq!(summary["documents"].as_array().unwrap().len(), 1);
        assert_eq!(
            summary["documents"][0]["doc_id"],
            std::env::var("IMCP_TEST_IDLE_ID").unwrap()
        );
        std::process::exit(17);
    }

    #[test]
    fn replaced_document_directory_does_not_receive_applied_or_rollback() {
        for restore_in_flight in [false, true] {
            let (_dir, registry, id, original) = fixture();
            let entry = &registry.entries[&id];
            let directory = registry.workspace.roots[0].join(entry.directory());
            let moved = directory.with_extension("moved");
            let edit = || {
                style::apply(
                    &registry,
                    "set_fill",
                    &json!({"doc_id":id,"object_ids":["r"],"color":"red"}),
                )
            };
            let initial = restore_in_flight.then(|| edit().unwrap());
            AFTER_WORKING_TEST.with(|hook| {
                let path = directory.clone();
                let moved = moved.clone();
                *hook.borrow_mut() = Some(Box::new(move || {
                    std::fs::rename(&path, &moved).unwrap();
                    std::fs::create_dir_all(path.join("working")).unwrap();
                    std::fs::write(path.join("working/document.svg"), b"<svg/>").unwrap();
                }));
            });
            let result = match initial {
                Some(change) => restore(&registry, &id, change["snapshot_id"].as_str().unwrap()),
                None => edit(),
            };
            assert!(result.unwrap_err().contains("document directory changed"));
            assert_eq!(
                std::fs::read(directory.join("working/document.svg")).unwrap(),
                b"<svg/>"
            );
            assert!(!directory.join("operations").exists());
            assert_eq!(
                std::fs::read_dir(moved.join("recovery")).unwrap().count(),
                1
            );
            assert_eq!(std::fs::read(moved.join("original.svg")).unwrap(), original);
        }
    }

    #[test]
    fn commit_refuses_changed_head_or_recovery_journal_without_overwriting_them() {
        for restore_in_flight in [false, true] {
            for interruption in [
                "legacy recovery",
                "foreign edit",
                "removed journal",
                "changed journal",
            ] {
                let (_dir, registry, id, _original) = fixture();
                let directory = registry.workspace.roots[0].join(registry.entries[&id].directory());
                let edit = || {
                    style::apply(
                        &registry,
                        "set_fill",
                        &json!({"doc_id":id,"object_ids":["r"],"color":"red"}),
                    )
                };
                let initial = restore_in_flight.then(|| edit().unwrap());
                let working = directory.join("working/document.svg");
                let before = std::fs::read(&working).unwrap();
                let (send, receive) = std::sync::mpsc::channel();
                AFTER_WORKING_TEST.with(|hook| {
                    *hook.borrow_mut() = Some(Box::new(move || {
                        let journal = std::fs::read_dir(directory.join("recovery"))
                            .unwrap()
                            .next()
                            .unwrap()
                            .unwrap()
                            .path();
                        let audit = directory
                            .join("operations")
                            .join(journal.file_name().unwrap());
                        match interruption {
                            "legacy recovery" => {
                                std::fs::write(&working, before).unwrap();
                                let mut record: Value =
                                    serde_json::from_slice(&std::fs::read(&audit).unwrap())
                                        .unwrap();
                                record["status"] = json!("discarded");
                                std::fs::write(&audit, serde_json::to_vec(&record).unwrap())
                                    .unwrap();
                                std::fs::remove_file(&journal).unwrap();
                            }
                            "foreign edit" => {
                                std::fs::write(&working, b"<svg id='foreign'/>").unwrap()
                            }
                            "removed journal" => std::fs::remove_file(&journal).unwrap(),
                            _ => std::fs::write(&journal, b"{}").unwrap(),
                        }
                        for path in [working, journal, audit] {
                            send.send((path.clone(), std::fs::read(path).ok())).unwrap();
                        }
                    }));
                });
                let result = match initial {
                    Some(change) => {
                        restore(&registry, &id, change["snapshot_id"].as_str().unwrap())
                    }
                    None => edit(),
                };
                assert!(result.is_err(), "{interruption}: {result:?}");
                let observed = receive.try_iter().collect::<Vec<_>>();
                assert_eq!(observed.len(), 3);
                for (path, expected) in observed {
                    assert_eq!(std::fs::read(path).ok(), expected, "{interruption}");
                }
            }
        }
    }

    #[test]
    fn startup_skips_in_flight_edit_and_restore() {
        let (_dir, mut registry, id, original) = fixture();
        let idle = registry.open(&json!({"path":"fixture.svg"})).unwrap()["doc_id"]
            .as_str()
            .unwrap()
            .to_owned();
        snapshot(&registry, &registry.entries[&idle], None, None).unwrap();
        let entry = &registry.entries[&id];
        let working = registry.workspace.roots[0].join(entry.working());
        let sweep_during_publication = || {
            let root = registry.workspace.roots[0].clone();
            let path = working.clone();
            let idle = idle.clone();
            AFTER_WORKING_TEST.with(|hook| {
                *hook.borrow_mut() = Some(Box::new(move || {
                    let published = std::fs::read(&path).unwrap();
                    let child = crate::process::run_bounded_with_env(
                        &std::env::current_exe().unwrap(),
                        &[
                            "--exact".into(),
                            "transaction::tests::child_startup_sweep".into(),
                            "--ignored".into(),
                            "--nocapture".into(),
                        ],
                        std::time::Duration::from_secs(10),
                        4096,
                        &[
                            ("IMCP_TEST_SWEEP_ROOT", root.as_os_str()),
                            ("IMCP_TEST_IDLE_ID", idle.as_ref()),
                        ],
                    )
                    .unwrap();
                    assert_eq!(std::fs::read(&path).unwrap(), published);
                    assert_eq!(
                        child.exit_code,
                        17,
                        "{}",
                        String::from_utf8_lossy(&child.stderr)
                    );
                }));
            });
        };
        sweep_during_publication();
        let change = style::apply(
            &registry,
            "set_fill",
            &json!({"doc_id": id, "object_ids": ["r"], "color": "red"}),
        )
        .unwrap();
        assert_eq!(change["changed"], true);
        assert_ne!(std::fs::read(&working).unwrap(), original);
        sweep_during_publication();
        let restored = restore(&registry, &id, change["snapshot_id"].as_str().unwrap()).unwrap();
        assert_eq!(std::fs::read(&working).unwrap(), original);
        for result in [&change, &restored] {
            let op = result["operation_id"].as_str().unwrap();
            let audit = registry
                .workspace
                .read(entry.root, &record_path(entry, op), 65536)
                .unwrap();
            assert_eq!(
                serde_json::from_slice::<Value>(&audit).unwrap()["status"],
                "applied"
            );
        }
        let summary = crate::retention::sweep(&registry);
        assert_eq!(summary["failures"], 0);
        assert_eq!(summary["documents"].as_array().unwrap().len(), 2);
    }

    fn fixture() -> (tempfile::TempDir, Registry, String, Vec<u8>) {
        let directory = tempfile::tempdir().unwrap();
        let workspace = Workspace {
            roots: vec![directory.path().canonicalize().unwrap()],
            max_input: 52428800,
            max_output: 104857600,
        };
        let original = br##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><rect id="r" width="10" height="10" fill="#123"/></svg>"##.to_vec();
        workspace
            .write_new(0, Path::new("fixture.svg"), &original)
            .unwrap();
        let mut registry = Registry {
            workspace,
            entries: indexmap::IndexMap::new(),
        };
        let id = registry.open(&json!({"path":"fixture.svg"})).unwrap()["doc_id"]
            .as_str()
            .unwrap()
            .to_string();
        (directory, registry, id, original)
    }

    #[test]
    fn snapshot_cannot_outgrow_its_own_reader_or_retention_limit() {
        let (_dir, mut registry, id, _) = fixture();
        let entry = &registry.entries[&id];
        let first = snapshot(&registry, entry, None, None).unwrap();
        let dir = registry.workspace.roots[0]
            .join(entry.directory())
            .join("snapshots");
        let path = dir.join("index.json");
        let original = std::fs::read(&path).unwrap();
        registry.workspace.max_output = original.len();
        assert!(snapshot(&registry, entry, Some("second"), None).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert_eq!(list_snapshots(&registry, entry).unwrap(), vec![first]);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);

        std::fs::write(&path, b"[[]]").unwrap();
        assert!(snapshot(&registry, entry, None, None).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"[[]]");

        let full = serde_json::to_vec(&json!({"snapshots":vec![json!({"seq":1});10_000]})).unwrap();
        registry.workspace.max_output = 10 * 1024 * 1024;
        std::fs::write(&path, &full).unwrap();
        assert!(snapshot(&registry, entry, None, None).is_err());
        let operations = dir.parent().unwrap().join("operations");
        let count = || std::fs::read_dir(&operations).unwrap().count();
        let prior = count();
        assert!(
            style::apply(
                &registry,
                "set_fill",
                &json!({"doc_id":id,"object_ids":["r"],"color":"red"})
            )
            .is_err()
        );
        assert_eq!(count(), prior);
        assert_eq!(std::fs::read(path).unwrap(), full);
        assert_eq!(std::fs::read_dir(dir).unwrap().count(), 2);
    }

    #[test]
    fn tiny_output_cap_does_not_hide_the_recovery_journal() {
        let (_dir, mut registry, id, _) = fixture();
        registry.workspace.max_output = 256;
        let change = style::apply(
            &registry,
            "set_fill",
            &json!({"doc_id":id,"object_ids":["r"],"color":"red"}),
        )
        .unwrap();
        assert_eq!(change["changed"], true);
        let entry = &registry.entries[&id];
        let lock = entry.lock(&registry.workspace).unwrap();
        assert_eq!(
            crate::recovery::recover_document(&registry, &lock).unwrap(),
            0
        );
    }

    #[test]
    fn publication_refuses_a_snapshot_plan_superseded_by_another_writer() {
        for existing in [false, true] {
            let (_dir, registry, id, original) = fixture();
            let ws = &registry.workspace;
            let entry = &registry.entries[&id];
            let lock = entry.lock(ws).unwrap();
            if existing {
                snapshot_locked(&registry, &lock, None, None).unwrap();
            }
            let plan = prepare_snapshot(&registry, entry, None, None, original.len()).unwrap();
            let index = entry.directory().join("snapshots/index.json");
            let replacement = br#"{"snapshots":[]}"#;
            ws.atomic_write(entry.root, &index, replacement).unwrap();
            let files = || {
                let mut names = ws
                    .directory_entries(entry.root, index.parent().unwrap())
                    .unwrap();
                names.sort_unstable();
                names
            };
            let before = files();

            let result = publish_snapshot(&registry, &lock, plan, &original);
            assert!(result.unwrap_err().contains("index changed"));
            assert_eq!(ws.read(entry.root, &index, 1024).unwrap(), replacement);
            assert_eq!(files(), before);
            assert_eq!(
                ws.read(entry.root, &entry.working(), 1024).unwrap(),
                original
            );
        }
    }

    #[test]
    fn renderer_cannot_publish_an_index_changed_during_dispatch() {
        let (_dir, registry, id, _) = fixture();
        let entry = &registry.entries[&id];
        let index = entry.directory().join("snapshots/index.json");
        let replacement = br#"{"snapshots":[]}"#;
        let result = apply(&registry, &id, "test", json!({}), "low", None, |doc| {
            registry.workspace.atomic_write(0, &index, replacement)?;
            doc.get_root_element()
                .unwrap()
                .set_attribute("id", "changed")
                .unwrap();
            Ok("test".into())
        });
        assert!(result.unwrap_err().contains("index changed"));
        assert_eq!(
            registry.workspace.read(0, &index, 1024).unwrap(),
            replacement
        );
    }

    #[test]
    fn external_change_during_staging_is_preserved() {
        let (_dir, registry, id, _) = fixture();
        let entry = &registry.entries[&id];
        let changed = b"<svg id='external'/>";
        let result = apply(&registry, &id, "test", json!({}), "low", None, |doc| {
            registry
                .workspace
                .atomic_write(0, &entry.working(), changed)?;
            doc.get_root_element()
                .unwrap()
                .set_attribute("id", "new")
                .unwrap();
            Ok("test".into())
        });
        assert!(result.unwrap_err().contains("working SVG changed"));
        assert_eq!(
            registry.workspace.read(0, &entry.working(), 4096).unwrap(),
            changed
        );
    }

    #[test]
    fn noop_does_not_even_create_then_remove_a_proposed_record() {
        use std::os::fd::AsRawFd;
        let (_directory, registry, id, _original) = fixture();
        let entry = &registry.entries[&id];
        let operations = registry.workspace.roots[0]
            .join(entry.directory())
            .join("operations");
        let directory = std::fs::File::open(&operations).unwrap();
        let times = [libc::timespec {
            tv_sec: 1,
            tv_nsec: 0,
        }; 2];
        // SAFETY: an owned synthetic directory FD and two valid timespecs.
        assert_eq!(
            unsafe { libc::futimens(directory.as_raw_fd(), times.as_ptr()) },
            0
        );
        let before = directory.metadata().unwrap().modified().unwrap();
        let result = style::apply(
            &registry,
            "set_fill",
            &json!({"doc_id":id,"object_ids":["r"],"color":"#112233"}),
        )
        .unwrap();
        assert_eq!(result["changed"], false);
        assert_eq!(directory.metadata().unwrap().modified().unwrap(), before);
        assert_eq!(std::fs::read_dir(&operations).unwrap().count(), 0);
    }

    #[test]
    fn noop_change_and_byte_exact_restore() {
        let (_directory, registry, id, original) = fixture();
        let entry = &registry.entries[&id];
        let noop = style::apply(
            &registry,
            "set_fill",
            &json!({"doc_id":id,"object_ids":["r"],"color":"#112233"}),
        )
        .unwrap();
        assert_eq!(noop["changed"], false);
        assert!(list_snapshots(&registry, entry).unwrap().is_empty());
        assert_eq!(
            std::fs::read_dir(
                registry.workspace.roots[0]
                    .join(entry.directory())
                    .join("operations")
            )
            .unwrap()
            .count(),
            0
        );
        let change = style::apply(
            &registry,
            "set_fill",
            &json!({"doc_id":id,"object_ids":["r"],"color":"blue"}),
        )
        .unwrap();
        assert_eq!(change["changed"], true);
        assert_eq!(list_snapshots(&registry, entry).unwrap().len(), 1);
        assert_eq!(
            registry
                .workspace
                .read(0, &entry.directory().join("original.svg"), 52428800)
                .unwrap(),
            original
        );
        restore(&registry, &id, change["snapshot_id"].as_str().unwrap()).unwrap();
        assert_eq!(
            registry
                .workspace
                .read(0, &entry.working(), 52428800)
                .unwrap(),
            original
        );
        assert_eq!(list_snapshots(&registry, entry).unwrap().len(), 2);
    }

    #[test]
    fn batch_rollback_and_eager_validation() {
        let (_directory, registry, id, original) = fixture();
        let entry = &registry.entries[&id];
        let invalid = json!({"doc_id":id,"edits":[{"op":"set_fill","object_ids":["r"],"color":"red"},
            {"op":"set_fill","object_ids":["absent"],"color":"blue"}]});
        assert_eq!(
            batch::apply(&registry, &invalid).unwrap_err(),
            "object id not found in document"
        );
        assert_eq!(
            registry
                .workspace
                .read(0, &entry.working(), 52428800)
                .unwrap(),
            original
        );
        assert!(list_snapshots(&registry, entry).unwrap().is_empty());
        let records: Vec<_> = std::fs::read_dir(
            registry.workspace.roots[0]
                .join(entry.directory())
                .join("operations"),
        )
        .unwrap()
        .collect();
        assert_eq!(records.len(), 1);
        let record: Value =
            serde_json::from_slice(&std::fs::read(records[0].as_ref().unwrap().path()).unwrap())
                .unwrap();
        assert_eq!(record["status"], "discarded");
        let invalid = json!({"doc_id":id,"edits":[{"op":"set_fill","object_ids":["r"],"color":"red;display:none"}]});
        assert!(batch::apply(&registry, &invalid).is_err());
        assert_eq!(
            std::fs::read_dir(
                registry.workspace.roots[0]
                    .join(entry.directory())
                    .join("operations")
            )
            .unwrap()
            .count(),
            1
        );
        let result = batch::apply(
            &registry,
            &json!({"doc_id":id,"edits":[{"op":"set_fill","object_ids":["r"],"color":"blue"},
            {"op":"set_opacity","object_ids":["r"],"opacity":0.5}]}),
        )
        .unwrap();
        assert_eq!(result["edit_count"], 2);
        assert_eq!(list_snapshots(&registry, entry).unwrap().len(), 1);
    }

    #[test]
    fn repeat_and_fragment_batch_share_approval_rollback_and_one_snapshot() {
        let (_directory, registry, id, original) = fixture();
        let entry = &registry.entries[&id];
        let repeat = json!({"op":"repeat_objects","object_id":"r","group_id":"repeated",
            "placement":{"kind":"polyline","points":[{"x":0,"y":0},{"x":15,"y":0}],"count":2}});
        let replacement = json!({"op":"replace_svg_fragment","object_id":"r",
            "svg":"<rect xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\" fill=\"blue\"/>",
            "reference_policy":"allow_retained"});
        let mut args = json!({"doc_id":id,"edits":[repeat,replacement]});
        assert_eq!(
            batch::apply(&registry, &args).unwrap_err(),
            "high-risk operation requires explicit approval"
        );
        assert!(list_snapshots(&registry, entry).unwrap().is_empty());
        args["approval_token"] = json!("approved");
        args["edits"]
            .as_array_mut()
            .unwrap()
            .push(json!({"op":"set_fill","object_ids":["missing"],"color":"red"}));
        assert_eq!(
            batch::apply(&registry, &args).unwrap_err(),
            "object id not found in document"
        );
        assert_eq!(
            registry
                .workspace
                .read(0, &entry.working(), 52428800)
                .unwrap(),
            original
        );
        assert!(list_snapshots(&registry, entry).unwrap().is_empty());
        args["edits"].as_array_mut().unwrap().pop();
        let result = batch::apply(&registry, &args).unwrap();
        assert_eq!(result["risk_class"], "high");
        assert_eq!(result["edit_count"], 2);
        assert_eq!(list_snapshots(&registry, entry).unwrap().len(), 1);
        restore(&registry, &id, result["snapshot_id"].as_str().unwrap()).unwrap();
        assert_eq!(
            registry
                .workspace
                .read(0, &entry.working(), 52428800)
                .unwrap(),
            original
        );
    }

    #[test]
    fn approval_and_tampered_snapshot_fail_before_mutation() {
        let (_directory, registry, id, original) = fixture();
        let entry = &registry.entries[&id];
        assert_eq!(
            apply(
                &registry,
                &id,
                "delete_object",
                json!({}),
                "high",
                Some("  "),
                |_| Ok("ignored".into())
            )
            .unwrap_err(),
            "high-risk operation requires explicit approval"
        );
        assert_eq!(
            restore(&registry, &id, "../../fixture.svg").unwrap_err(),
            "snapshot not found"
        );
        let mut checkpoint = snapshot(&registry, entry, None, None).unwrap();
        checkpoint["file"] = json!("../../fixture.svg");
        registry
            .workspace
            .atomic_write(
                0,
                &entry.directory().join("snapshots/index.json"),
                &serde_json::to_vec(&json!({"snapshots":[checkpoint]})).unwrap(),
            )
            .unwrap();
        assert_eq!(
            restore(&registry, &id, checkpoint["snapshot_id"].as_str().unwrap()).unwrap_err(),
            "snapshot not found"
        );
        assert_eq!(
            registry
                .workspace
                .read(0, &entry.working(), 52428800)
                .unwrap(),
            original
        );
    }

    #[test]
    fn audit_failure_rolls_back_and_never_follows_a_replaced_directory() {
        let (_directory, registry, id, original) = fixture();
        let entry = &registry.entries[&id];
        let outside = tempfile::tempdir().unwrap();
        let operations = registry.workspace.roots[0]
            .join(entry.directory())
            .join("operations");
        let moved = operations.with_extension("saved");
        let result = apply(
            &registry,
            &id,
            "set_fill",
            json!({}),
            "medium",
            None,
            |document| {
                let mut node = crate::document::elements(document.get_root_element().unwrap())
                    .pop()
                    .unwrap();
                node.set_property("fill", "red").unwrap();
                std::fs::rename(&operations, &moved).unwrap();
                std::os::unix::fs::symlink(outside.path(), &operations).unwrap();
                Ok("simulated audit directory replacement".into())
            },
        );
        assert!(result.is_err());
        assert_eq!(
            registry
                .workspace
                .read(0, &entry.working(), 52428800)
                .unwrap(),
            original
        );
        assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
    }

    #[test]
    fn final_audit_failure_after_edit_or_restore_recovers_from_durable_journal() {
        for restoring in [false, true] {
            let (_directory, registry, id, original) = fixture();
            let entry = &registry.entries[&id];
            let initial = if restoring {
                Some(
                    style::apply(
                        &registry,
                        "set_fill",
                        &json!({"doc_id":id,"object_ids":["r"],"color":"blue"}),
                    )
                    .unwrap(),
                )
            } else {
                None
            };
            let before = registry
                .workspace
                .read(0, &entry.working(), 52428800)
                .unwrap();
            let outside = tempfile::tempdir().unwrap();
            let operations = registry.workspace.roots[0]
                .join(entry.directory())
                .join("operations");
            let moved = operations.with_extension("saved");
            let hook_operations = operations.clone();
            let hook_moved = moved.clone();
            let hook_outside = outside.path().to_owned();
            AFTER_WORKING_TEST.with(|hook| {
                *hook.borrow_mut() = Some(Box::new(move || {
                    std::fs::rename(&hook_operations, &hook_moved).unwrap();
                    std::os::unix::fs::symlink(&hook_outside, &hook_operations).unwrap();
                }))
            });
            let result = if let Some(initial) = initial {
                restore(&registry, &id, initial["snapshot_id"].as_str().unwrap())
            } else {
                style::apply(
                    &registry,
                    "set_fill",
                    &json!({"doc_id":id,"object_ids":["r"],"color":"red"}),
                )
            };
            assert!(result.unwrap_err().contains("rolled back"));
            assert_eq!(
                registry
                    .workspace
                    .read(0, &entry.working(), 52428800)
                    .unwrap(),
                before
            );
            assert_eq!(
                registry
                    .workspace
                    .read(0, &entry.directory().join("original.svg"), 52428800)
                    .unwrap(),
                original
            );
            assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
            let lock = entry.lock(&registry.workspace).unwrap();
            assert!(crate::recovery::recover_document(&registry, &lock).is_err());
            assert_eq!(
                registry
                    .workspace
                    .directory_entries(0, &entry.directory().join("recovery"))
                    .unwrap()
                    .len(),
                1
            );
            std::fs::remove_file(&operations).unwrap();
            std::fs::rename(moved, operations).unwrap();
            assert_eq!(
                crate::recovery::recover_document(&registry, &lock).unwrap(),
                1
            );
            assert_eq!(
                registry
                    .workspace
                    .read(0, &entry.working(), 52428800)
                    .unwrap(),
                before
            );
            assert!(
                registry
                    .workspace
                    .directory_entries(0, &entry.directory().join("recovery"))
                    .unwrap()
                    .is_empty()
            );
        }
    }
}
