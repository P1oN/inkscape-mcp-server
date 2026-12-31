//! Explicit bounded retention; never part of a mutating tool's implicit flow.
use crate::{
    document::{DocumentLock, Entry, Registry},
    preview, transaction,
    workspace::Workspace,
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};
fn setting(key: &str, default: i64) -> i64 {
    std::env::var(format!("INKSCAPE_MCP_{key}"))
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(default)
}
fn clock(text: &str) -> Option<f64> {
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|d| d.timestamp() as f64 + d.timestamp_subsec_nanos() as f64 / 1e9)
        .or_else(|| {
            chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f")
                .ok()
                .map(|d| {
                    d.and_utc().timestamp() as f64
                        + d.and_utc().timestamp_subsec_nanos() as f64 / 1e9
                })
        })
}
fn selected(
    entries: &[Value],
    now: f64,
    keep_n: i64,
    days: i64,
    hard_n: i64,
    bytes: i64,
) -> HashSet<String> {
    let mut ordered = entries.iter().collect::<Vec<_>>();
    ordered.sort_by_key(|e| e["seq"].as_i64().unwrap_or(0));
    let cut = if keep_n > 0 {
        ordered.len().saturating_sub(keep_n as usize)
    } else {
        ordered.len()
    };
    let mut kept = ordered
        .iter()
        .enumerate()
        .filter(|(i, e)| {
            *i >= cut
                || (days > 0
                    && e["created_at"]
                        .as_str()
                        .and_then(clock)
                        .is_none_or(|stamp| stamp >= now - days as f64 * 86400.))
        })
        .map(|(_, e)| *e)
        .collect::<Vec<_>>();
    if hard_n >= 0 && kept.len() > hard_n as usize {
        kept.drain(..kept.len() - hard_n as usize);
    }
    if bytes >= 0 {
        let mut total = kept
            .iter()
            .map(|e| e["size_bytes"].as_u64().unwrap_or(0) as u128)
            .sum::<u128>();
        let mut cut = 0;
        while total > bytes as u128 && cut < kept.len() {
            total -= kept[cut]["size_bytes"].as_u64().unwrap_or(0) as u128;
            cut += 1;
        }
        kept.drain(..cut);
    }
    kept.into_iter()
        .filter_map(|e| e["snapshot_id"].as_str().map(str::to_owned))
        .collect()
}
fn files(ws: &Workspace, root: usize, dir: &Path) -> Result<Vec<String>, String> {
    match ws.file_kind(root, dir) {
        Ok(Some(kind)) if kind == libc::S_IFDIR => (),
        _ => return Ok(vec![]),
    }
    let mut files = ws
        .directory_entries(root, dir)?
        .into_iter()
        .filter(|(_, kind)| *kind == libc::S_IFREG)
        .map(|(name, _)| name)
        .collect::<Vec<_>>();
    files.sort();
    Ok(files)
}
fn record_valid(record: &Value, live: bool) -> bool {
    let required = if live {
        vec![
            "operation_id",
            "tool",
            "risk_class",
            "created_at",
            "updated_at",
        ]
    } else {
        vec![
            "operation_id",
            "doc_id",
            "tool",
            "risk_class",
            "created_at",
            "updated_at",
        ]
    };
    let maps = ["policy_decision", "previews"]
        .iter()
        .all(|key| record.get(*key).is_none_or(Value::is_object));
    let arrays = if live {
        vec!["selection", "affected_ids", "diff_artifacts"]
    } else {
        vec!["artifacts", "logs"]
    };
    let lists = arrays.iter().all(|key| {
        record.get(*key).is_none_or(|v| {
            v.as_array()
                .is_some_and(|items| items.iter().all(Value::is_string))
        })
    });
    let previews = record.get("previews").is_none_or(|v| {
        v.as_object()
            .is_some_and(|map| map.values().all(Value::is_string))
    });
    let invocation = live
        || record
            .get("invocation")
            .is_none_or(|v| v.is_null() || v.is_object());
    maps && lists
        && previews
        && invocation
        && required.iter().all(|k| record[*k].is_string())
        && record["params"].is_object()
        && record["risk_class"]
            .as_str()
            .is_some_and(|s| ["low", "medium", "high", "restricted"].contains(&s))
        && record.get("status").is_none_or(|s| {
            s.as_str()
                .is_some_and(|s| ["proposed", "applied", "discarded", "reverted"].contains(&s))
        })
        && record
            .get("snapshot_id")
            .is_none_or(|v| v.is_null() || v.is_string())
}
fn read_record(ws: &Workspace, root: usize, path: &Path) -> Option<Value> {
    ws.read(root, path, transaction::RECORD_BYTES)
        .ok()
        .and_then(|v| serde_json::from_slice(&v).ok())
}
// Bound additional PNG reads across the whole sweep, including failed checks.
// A deferred record remains the only authority for the next maintenance pass.
const PREVIEW_BUDGET: u64 = 256 * 1024 * 1024;

struct Preview {
    path: PathBuf,
    digest: String,
    bytes: u64,
}

fn owned_preview(
    ws: &Workspace,
    entry: &Entry,
    record: &Value,
    operation: &str,
    phase: &str,
) -> Option<Preview> {
    let relative = preview::operation_path(operation, phase);
    let digest = record["preview_sha256"][phase].as_str()?;
    if record["previews"][phase] != relative
        || digest.len() != 64
        || !digest.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    // Never use a path supplied by the record for filesystem access.
    let path = entry.directory().join(relative);
    let (bytes, _) = ws.regular_info(entry.root, &path, false).ok()??;
    (bytes >= 8 && bytes <= ws.max_output as u64).then(|| Preview {
        path,
        digest: digest.to_owned(),
        bytes,
    })
}

fn protect_references(record: &Value, protected: &mut HashSet<String>) -> bool {
    let previews = record["previews"]
        .as_object()
        .into_iter()
        .flat_map(|p| p.values());
    let other = ["artifacts", "logs"]
        .into_iter()
        .filter_map(|k| record[k].as_array())
        .flatten();
    for reference in previews.chain(other).filter_map(Value::as_str) {
        // Also protect root-qualified, aliased and case-insensitive references.
        if let Some(name) = Path::new(reference).file_name().and_then(|n| n.to_str())
            && name.len() <= 32
            && name.to_ascii_lowercase().starts_with("op-op_")
        {
            if protected.len() >= 2 * transaction::SNAPSHOT_INDEX_LIMIT {
                return false;
            }
            protected.insert(name.to_ascii_lowercase());
        }
    }
    true
}

fn prune_operations(
    ws: &Workspace,
    lock: &DocumentLock<'_>,
    retained_snapshots: &HashSet<&str>,
    retained_operations: &HashSet<&str>,
    budget: &mut u64,
) -> Result<(Vec<String>, u64), String> {
    let entry = lock.entry;
    let directory = entry.directory().join("operations");
    let mut operations = vec![];
    if !matches!(
        ws.file_kind(entry.root, &directory),
        Ok(Some(libc::S_IFDIR))
    ) {
        return Ok((operations, 0));
    }
    let mut records = ws.directory_entries(entry.root, &directory)?;
    records.sort_unstable();
    let mut pending = vec![];
    let mut protected = HashSet::new();
    let mut complete = transaction::valid_id(&entry.id, "d_");
    for (name, kind) in records {
        if !name.starts_with("op_") || !name.ends_with(".json") {
            continue;
        }
        let path = directory.join(&name);
        if kind != libc::S_IFREG {
            complete = false;
            continue;
        }
        let Some(record) = read_record(ws, entry.root, &path).filter(|v| record_valid(v, false))
        else {
            complete = false;
            continue;
        };
        let operation = record["operation_id"].as_str().unwrap();
        if record["doc_id"] == entry.id
            && transaction::valid_id(operation, "op_")
            && name == format!("{operation}.json")
            && let Some(snap) = record["snapshot_id"].as_str()
            && transaction::valid_id(snap, "snap_")
            // A damaged record can point to a missing snapshot. The reverse
            // link from a kept index row still owns the record and its PNGs.
            && !retained_snapshots.contains(snap)
            && !retained_operations.contains(operation)
        {
            let mut previews = vec![];
            if complete && record["status"] == "applied" {
                previews.extend(
                    ["before", "after"]
                        .into_iter()
                        .filter_map(|phase| owned_preview(ws, entry, &record, operation, phase)),
                );
            }
            let bytes = previews.iter().map(|p| p.bytes).sum::<u64>();
            lock.verify(ws)?;
            if bytes <= *budget
                && let Ok(Some(_)) = ws.regular_info(entry.root, &path, true)
            {
                *budget -= bytes;
                pending.extend(previews);
                operations.push(operation.to_owned());
                continue;
            }
        }
        complete = complete && protect_references(&record, &mut protected);
    }
    // Commit record removal first. A crash may leave an unclaimed PNG, never
    // an instruction to scan for it or to remove a retained record's preview.
    let mut freed = 0u64;
    if complete && !pending.is_empty() {
        lock.verify(ws)?;
        ws.directory_file(entry.root, &directory)?
            .sync_all()
            .map_err(|_| "operation directory sync failed")?;
        for png in pending {
            let name = png.path.file_name().unwrap().to_str().unwrap();
            lock.verify(ws)?;
            if !protected.contains(name)
                && let Ok(Some((size, _))) =
                    ws.remove_verified(entry.root, &png.path, png.bytes, &png.digest)
            {
                freed = freed.saturating_add(size);
            }
        }
    }
    Ok((operations, freed))
}

fn snapshots(
    registry: &Registry,
    lock: &DocumentLock<'_>,
    now: f64,
    budget: &mut u64,
) -> Result<Value, String> {
    let entry = lock.entry;
    let entries = transaction::list_snapshots(registry, entry)?;
    if entries.len() > transaction::SNAPSHOT_INDEX_LIMIT {
        return Err("snapshot entry limit exceeded".into());
    }
    if entries.iter().any(|e| {
        !e["snapshot_id"].is_string()
            || !e["file"].is_string()
            || !e["created_at"].is_string()
            || e["seq"].as_i64().is_none()
            || e["size_bytes"].as_u64().is_none()
    }) {
        return Err("snapshot index could not be parsed".into());
    }
    let keep = selected(
        &entries,
        now,
        setting("SNAPSHOT_KEEP_N", 50),
        setting("SNAPSHOT_KEEP_DAYS", 30),
        setting("SNAPSHOT_HARD_MAX_N", 500),
        setting("SNAPSHOT_HARD_MAX_BYTES", 5 * 1024 * 1024 * 1024),
    );
    let mut kept = vec![];
    let mut removed = vec![];
    let mut expired = vec![];
    let mut filenames = HashSet::new();
    let mut freed = 0u64;
    for e in entries {
        let Some(id) = e["snapshot_id"].as_str() else {
            return Err("snapshot index could not be parsed".into());
        };
        let Some(file) = e["file"].as_str() else {
            return Err("snapshot index could not be parsed".into());
        };
        if file.len() > 255 || !filenames.insert(file.to_ascii_lowercase()) {
            return Err("invalid or duplicate snapshot filename".into());
        }
        if keep.contains(id)
            || !file.ends_with(".svg")
            || Path::new(file).file_name().and_then(|v| v.to_str()) != Some(file)
            || file.contains('\0')
        {
            kept.push(e);
            continue;
        }
        let path = entry.directory().join("snapshots").join(file);
        if registry
            .workspace
            .regular_info(entry.root, &path, false)
            .is_err()
        {
            kept.push(e);
        } else {
            removed.push(id.to_owned());
            expired.push(path);
        }
    }
    if !removed.is_empty() {
        // A compact legacy index may exceed the reader's limit after pretty
        // printing. Publish a readable index before unlinking anything.
        let encoded = transaction::encode_snapshots(&kept, registry.workspace.max_output)?;
        lock.verify(&registry.workspace)?;
        registry.workspace.atomic_write(
            entry.root,
            &entry.directory().join("snapshots/index.json"),
            &encoded,
        )?;
        for path in expired {
            lock.verify(&registry.workspace)?;
            if let Some((size, _)) = registry.workspace.regular_info(entry.root, &path, true)? {
                freed = freed.saturating_add(size);
            }
        }
    }
    let retained_snapshots = kept
        .iter()
        .filter_map(|e| e["snapshot_id"].as_str())
        .collect::<HashSet<_>>();
    let retained_operations = kept
        .iter()
        .filter_map(|e| e["operation_id"].as_str())
        .collect::<HashSet<_>>();
    // A valid empty index may still have records deferred by the read budget.
    let (operations, preview_bytes) = if registry
        .workspace
        .file_kind(entry.root, &entry.directory().join("snapshots/index.json"))?
        == Some(libc::S_IFREG)
    {
        prune_operations(
            &registry.workspace,
            lock,
            &retained_snapshots,
            &retained_operations,
            budget,
        )?
    } else {
        (vec![], 0)
    };
    freed = freed.saturating_add(preview_bytes);
    Ok(
        json!({"doc_id":entry.id,"pruned_snapshot_ids":removed,"pruned_operation_ids":operations,"retained_count":kept.len(),"freed_bytes":freed,"live_frames":null}),
    )
}
fn live(ws: &Workspace, root: usize, now: f64) -> Result<Value, String> {
    let dir = PathBuf::from(".inkscape-mcp/live/artifacts");
    let ops = PathBuf::from(".inkscape-mcp/live/operations");
    let mut protected = HashSet::new();
    for name in files(ws, root, &ops)? {
        if !name.starts_with("op_") || !name.ends_with(".json") {
            continue;
        }
        let Some(record) = read_record(ws, root, &ops.join(name)).filter(|r| record_valid(r, true))
        else {
            continue;
        };
        let mut refs = record["previews"]
            .as_object()
            .map(|p| p.values().collect::<Vec<_>>())
            .unwrap_or_default();
        if let Some(diff) = record["diff_artifacts"].as_array() {
            refs.extend(diff);
        }
        for val in refs {
            if let Some(name) = val
                .as_str()
                .and_then(|s| Path::new(s).file_name())
                .and_then(|n| n.to_str())
            {
                protected.insert(name.to_owned());
            }
        }
    }
    let mut frames = vec![];
    for name in files(ws, root, &dir)? {
        if !name.starts_with("live-view-") || !name.ends_with(".png") || protected.contains(&name) {
            continue;
        }
        if let Ok(Some((size, mtime))) = ws.regular_info(root, &dir.join(&name), false) {
            frames.push((name, size, mtime));
        }
    }
    frames.sort_by(|a, b| b.2.total_cmp(&a.2));
    let days = setting("LIVE_FRAME_KEEP_DAYS", 7);
    let max = setting("LIVE_FRAME_MAX_BYTES", 512 * 1024 * 1024);
    let (mut pruned, mut freed, mut retained, mut running) = (0u64, 0u64, 0u64, 0u128);
    for (name, size, mtime) in frames {
        let old = days > 0 && mtime < now - days as f64 * 86400.;
        let over = max > 0 && running + size as u128 > max as u128;
        if old || over {
            match ws.regular_info(root, &dir.join(name), true) {
                Ok(info) => {
                    pruned += 1;
                    freed = freed.saturating_add(info.map(|v| v.0).unwrap_or(0));
                }
                Err(_) => {
                    retained += 1;
                    running += size as u128;
                }
            }
        } else {
            retained += 1;
            running += size as u128;
        }
    }
    Ok(json!({"pruned_frames":pruned,"freed_bytes":freed,"retained_frames":retained}))
}
pub fn apply(registry: &Registry, args: &Value) -> Result<Value, String> {
    let id = args["doc_id"].as_str().ok_or("doc_id must be a string")?;
    let entry = registry.entries.get(id).ok_or("document id not found")?;
    let lock = entry.lock(&registry.workspace)?;
    crate::recovery::recover_document(registry, &lock)?;
    let now = chrono::Utc::now().timestamp_micros() as f64 / 1e6;
    let mut budget = PREVIEW_BUDGET;
    let mut result = snapshots(registry, &lock, now, &mut budget)?;
    drop(lock);
    result["live_frames"] = live(&registry.workspace, entry.root, now)?;
    Ok(result)
}

/// Explicit startup maintenance over persisted documents, independent of this
/// process's registry. Each root/document is isolated; no GUI or engine is used.
pub fn sweep(registry: &Registry) -> Value {
    sweep_at(registry, chrono::Utc::now().timestamp_micros() as f64 / 1e6)
}

fn sweep_at(registry: &Registry, now: f64) -> Value {
    let mut budget = PREVIEW_BUDGET;
    let mut documents = vec![];
    let mut frames = vec![];
    let mut failures = 0usize;
    for root in 0..registry.workspace.roots.len() {
        match registry
            .workspace
            .file_kind(root, Path::new(".inkscape-mcp"))
        {
            Ok(None) => continue,
            Ok(Some(kind)) if kind == libc::S_IFDIR => (),
            _ => {
                failures += 1;
                continue;
            }
        }
        let directory = Path::new(".inkscape-mcp/documents");
        let mut children = match registry.workspace.file_kind(root, directory) {
            Ok(None) => vec![],
            Ok(Some(kind)) if kind == libc::S_IFDIR => {
                match registry.workspace.directory_entries(root, directory) {
                    Ok(entries) => entries,
                    Err(_) => {
                        failures += 1;
                        vec![]
                    }
                }
            }
            _ => {
                failures += 1;
                vec![]
            }
        };
        children.sort_by(|a, b| a.0.cmp(&b.0));
        for (id, kind) in children {
            if kind != libc::S_IFDIR {
                continue;
            }
            let entry = Entry {
                id,
                root,
                source: crate::document::DocumentSource::Unregistered,
                opened_at: String::new(),
            };
            // A new document may still be registering its first snapshot. Do not
            // contend with its creator when there is no maintenance work yet.
            let index = entry.directory().join("snapshots/index.json");
            if !matches!(
                registry.workspace.file_kind(root, &index),
                Ok(Some(libc::S_IFREG))
            ) && matches!(
                registry
                    .workspace
                    .file_kind(root, &entry.directory().join("recovery")),
                Ok(None)
            ) {
                continue;
            }
            let lock = match entry.try_lock(&registry.workspace) {
                Ok(Some(lock)) => lock,
                Ok(None) => continue, // A live edit owns its journal and snapshots.
                Err(_) => {
                    failures += 1;
                    continue;
                }
            };
            if crate::recovery::recover_document(registry, &lock).is_err() {
                failures += 1;
                continue;
            }
            // Skip missing and nonregular indexes; descriptor descent refuses
            // linked/swapped ancestors before any snapshot or record mutation.
            if !matches!(
                registry.workspace.file_kind(root, &index),
                Ok(Some(libc::S_IFREG))
            ) {
                continue;
            }
            match snapshots(registry, &lock, now, &mut budget) {
                Ok(result) => documents.push(result),
                Err(_) => failures += 1,
            }
        }
        match live(&registry.workspace, root, now) {
            Ok(result) => frames.push(result),
            Err(_) => failures += 1,
        }
    }
    json!({"documents": documents, "live_frames": frames, "failures": failures})
}
#[cfg(test)]
mod tests {
    use super::*;

    fn persisted_fixture() -> (tempfile::TempDir, Registry, Entry) {
        let root = tempfile::tempdir().unwrap();
        let registry = Registry {
            workspace: Workspace {
                roots: vec![root.path().canonicalize().unwrap()],
                max_input: 52428800,
                max_output: 104857600,
            },
            entries: indexmap::IndexMap::new(),
        };
        let entry = Entry::new(
            0,
            crate::document::DocumentSource::WorkspaceFile("prior.svg".into()),
        );
        let directory = entry.directory();
        for name in ["original.svg", "working/document.svg"] {
            registry
                .workspace
                .write_new(0, &directory.join(name), b"preserved drawing")
                .unwrap();
        }
        let entries = (0..60).map(|seq| {
            let name = format!("snap_{seq:08x}.svg");
            registry.workspace.write_new(0, &directory.join("snapshots").join(&name), b"snapshot").unwrap();
            json!({"snapshot_id":format!("snap_{seq:08x}"),"file":name,"seq":seq,"created_at":"2000-01-01T00:00:00+00:00","size_bytes":8})
        }).collect::<Vec<_>>();
        registry
            .workspace
            .write_new(
                0,
                &directory.join("snapshots/index.json"),
                &serde_json::to_vec(&json!({"snapshots":entries})).unwrap(),
            )
            .unwrap();
        registry.workspace.write_new(0, &directory.join("operations/op_00000001.json"), &serde_json::to_vec(&json!({"operation_id":"op_00000001","doc_id":entry.id,"tool":"set_fill","risk_class":"medium","params":{},"snapshot_id":"snap_00000000","created_at":"2000-01-01T00:00:00+00:00","updated_at":"2000-01-01T00:00:00+00:00"})).unwrap()).unwrap();
        (root, registry, entry)
    }

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nexample";

    fn with_previews(registry: &Registry, entry: &Entry, seq: u32) -> Value {
        use sha2::{Digest, Sha256};
        let operation = format!("op_{seq:08x}");
        let mut record = transaction::record(&entry.id, "set_fill", "medium", json!({}), true);
        record["operation_id"] = json!(operation);
        record["snapshot_id"] = json!(format!("snap_{seq:08x}"));
        record["status"] = json!("applied");
        for phase in ["before", "after"] {
            let relative = preview::operation_path(&operation, phase);
            registry
                .workspace
                .write_new(0, &entry.directory().join(&relative), PNG)
                .unwrap();
            record["previews"][phase] = json!(relative);
            record["preview_sha256"][phase] = json!(format!("{:x}", Sha256::digest(PNG)));
        }
        record
    }

    #[test]
    fn retained_operation_link_protects_a_record_with_a_damaged_snapshot_id() {
        let (root, registry, entry) = persisted_fixture();
        let directory = root.path().join(entry.directory());
        let path = directory.join("snapshots/index.json");
        let mut rows = transaction::list_snapshots(&registry, &entry).unwrap();
        let mut record = with_previews(&registry, &entry, 10);
        rows[10]["operation_id"] = record["operation_id"].clone();
        std::fs::write(
            path,
            serde_json::to_vec(&json!({"snapshots":rows})).unwrap(),
        )
        .unwrap();
        record["snapshot_id"] = json!("snap_deadbeef");
        transaction::persist(&registry, &entry, &record).unwrap();
        for _ in 0..2 {
            let result = sweep_at(&registry, 2e9);
            assert_eq!(result["failures"], 0);
            assert!(directory.join("operations/op_0000000a.json").is_file());
            for phase in ["before", "after"] {
                let path = directory.join(record["previews"][phase].as_str().unwrap());
                assert_eq!(std::fs::read(path).unwrap(), PNG);
            }
        }
    }

    #[test]
    fn compact_retention_index_remains_readable_with_a_small_output_limit() {
        let (_root, mut registry, entry) = persisted_fixture();
        registry.workspace.max_output = 8192;
        let before = transaction::list_snapshots(&registry, &entry).unwrap();
        assert!(
            serde_json::to_vec_pretty(&json!({"snapshots":&before[10..]}))
                .unwrap()
                .len()
                > registry.workspace.max_output
        );
        let result = sweep_at(&registry, 2e9);
        assert_eq!(result["failures"], 0);
        assert_eq!(
            transaction::list_snapshots(&registry, &entry).unwrap(),
            &before[10..]
        );
    }

    #[test]
    fn refused_index_rewrite_preserves_snapshots_records_and_previews() {
        let (root, mut registry, entry) = persisted_fixture();
        let directory = root.path().join(entry.directory());
        let index = directory.join("snapshots/index.json");
        let record = with_previews(&registry, &entry, 1);
        transaction::persist(&registry, &entry, &record).unwrap();
        let operation = directory.join("operations/op_00000001.json");
        let original = std::fs::read(&operation).unwrap();
        // JSON numbers can expand even under compact serialization.
        let mut input = std::fs::read_to_string(&index).unwrap();
        let extras = ["1e10"; 1500].join(",");
        input.insert_str(
            input.rfind("}]}").unwrap(),
            &format!(",\"extras\":[{extras}]"),
        );
        std::fs::write(&index, &input).unwrap();
        registry.workspace.max_output = input.len();
        let rows = transaction::list_snapshots(&registry, &entry).unwrap();
        assert!(
            serde_json::to_vec(&json!({"snapshots":&rows[10..]}))
                .unwrap()
                .len()
                > input.len()
        );
        for _ in 0..2 {
            assert_eq!(sweep_at(&registry, 2e9)["failures"], 1);
            assert_eq!(std::fs::read_to_string(&index).unwrap(), input);
            assert_eq!(std::fs::read(&operation).unwrap(), original);
            assert_eq!(
                std::fs::read_dir(directory.join("snapshots"))
                    .unwrap()
                    .count(),
                61
            );
            for phase in ["before", "after"] {
                let path = directory.join(record["previews"][phase].as_str().unwrap());
                assert_eq!(std::fs::read(path).unwrap(), PNG);
            }
        }
    }

    #[test]
    fn full_index_does_not_require_listing_the_extra_index_file() {
        let (root, registry, entry) = persisted_fixture();
        let directory = root.path().join(entry.directory()).join("snapshots");
        let mut rows = transaction::list_snapshots(&registry, &entry).unwrap();
        for seq in rows.len()..transaction::SNAPSHOT_INDEX_LIMIT {
            let file = format!("snap_{seq:08x}.svg");
            std::fs::write(directory.join(&file), b"snapshot").unwrap();
            rows.push(json!({"snapshot_id":format!("snap_{seq:08x}"),"file":file,"seq":seq,"created_at":"2000-01-01T00:00:00+00:00","size_bytes":8}));
        }
        std::fs::write(
            directory.join("index.json"),
            serde_json::to_vec(&json!({"snapshots":rows})).unwrap(),
        )
        .unwrap();
        assert_eq!(
            std::fs::read_dir(&directory).unwrap().count(),
            transaction::SNAPSHOT_INDEX_LIMIT + 1
        );
        let result = sweep_at(&registry, 2e9);
        assert_eq!(result["failures"], 0);
        assert_eq!(std::fs::read_dir(directory).unwrap().count(), 51);
        assert_eq!(
            transaction::list_snapshots(&registry, &entry)
                .unwrap()
                .len(),
            50
        );
    }

    #[test]
    fn explicit_prune_and_startup_remove_only_the_six_expired_preview_pairs() {
        for startup in [false, true] {
            let (root, mut registry, entry) = persisted_fixture();
            for seq in 4..14 {
                let record = with_previews(&registry, &entry, seq);
                transaction::persist(&registry, &entry, &record).unwrap();
            }
            let dir = root
                .path()
                .join(entry.directory())
                .join("artifacts/preview");
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 20);
            let result = if startup {
                sweep_at(&registry, 2e9)["documents"][0].clone()
            } else {
                registry.entries.insert(entry.id.clone(), entry.clone());
                apply(&registry, &json!({"doc_id":entry.id})).unwrap()
            };
            assert_eq!(result["freed_bytes"], 80 + 12 * PNG.len());
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 8);
            for seq in 10..14 {
                for phase in ["before", "after"] {
                    assert!(dir.join(format!("op-op_{seq:08x}-{phase}.png")).is_file());
                }
            }
            assert_eq!(sweep_at(&registry, 2e9)["documents"][0]["freed_bytes"], 0);
        }
    }

    #[test]
    fn preserve_unowned_replaced_linked_and_shared_previews() {
        let (root, registry, entry) = persisted_fixture();
        let dir = root.path().join(entry.directory());
        let user = dir.join("mine.png");
        std::fs::write(&user, PNG).unwrap();
        let before = |seq: u32| dir.join(format!("artifacts/preview/op-op_{seq:08x}-before.png"));
        for seq in 1..=10 {
            let mut record = with_previews(&registry, &entry, seq);
            match seq {
                1 => record["preview_sha256"] = Value::Null,
                2 => std::fs::write(before(seq), b"\x89PNG\r\n\x1a\nchanged").unwrap(),
                3 => record["previews"]["before"] = json!("mine.png"),
                4 => record["doc_id"] = json!(format!("{}-foreign", entry.id)),
                5 => {
                    std::fs::remove_file(before(seq)).unwrap();
                    std::os::unix::fs::symlink(&user, before(seq)).unwrap();
                }
                6 => {
                    std::fs::remove_file(before(seq)).unwrap();
                    std::fs::hard_link(&user, before(seq)).unwrap();
                }
                7 => record["previews"]["before"] = record["previews"]["after"].clone(),
                10 => {
                    record["previews"]["extra"] =
                        json!("artifacts/preview/op-op_00000008-before.png");
                    record["artifacts"] = json!(["./artifacts/preview/op-op_00000009-before.png"]);
                }
                _ => {}
            }
            transaction::persist(&registry, &entry, &record).unwrap();
        }
        std::fs::write(before(99), PNG).unwrap();
        let result = sweep_at(&registry, 2e9);
        assert_eq!(result["failures"], 0);
        for seq in (1..=10).chain([99]) {
            assert!(before(seq).exists(), "unexpected removal {seq}");
        }
        assert_eq!(std::fs::read(user).unwrap(), PNG);
        assert!(before(5).is_symlink());
        assert!(
            !dir.join("artifacts/preview/op-op_00000002-after.png")
                .exists()
        );
    }

    #[test]
    fn mismatched_filename_invalid_snapshot_and_unreadable_peer_fail_closed() {
        let (root, registry, entry) = persisted_fixture();
        let dir = root.path().join(entry.directory());
        let ops = dir.join("operations");
        for seq in 1..=2 {
            let mut record = with_previews(&registry, &entry, seq);
            if seq == 2 {
                record["snapshot_id"] = json!("snap_short");
            }
            transaction::persist(&registry, &entry, &record).unwrap();
        }
        std::fs::rename(ops.join("op_00000001.json"), ops.join("op_00000003.json")).unwrap();
        let first = sweep_at(&registry, 2e9);
        assert_eq!(first["documents"][0]["pruned_operation_ids"], json!([]));
        std::fs::rename(ops.join("op_00000003.json"), ops.join("op_00000001.json")).unwrap();
        std::fs::write(ops.join("op_00000002.json"), b"{").unwrap();
        let next = sweep_at(&registry, 2e9);
        assert_eq!(
            next["documents"][0]["pruned_operation_ids"],
            json!(["op_00000001"])
        );
        assert_eq!(
            std::fs::read_dir(dir.join("artifacts/preview"))
                .unwrap()
                .count(),
            4
        );
    }

    #[test]
    fn exhausted_budget_keeps_the_owner_for_the_next_pass() {
        let (root, registry, entry) = persisted_fixture();
        let record = with_previews(&registry, &entry, 1);
        transaction::persist(&registry, &entry, &record).unwrap();
        let mut budget = PNG.len() as u64;
        let lock = entry.lock(&registry.workspace).unwrap();
        let first = snapshots(&registry, &lock, 2e9, &mut budget).unwrap();
        assert_eq!(first["pruned_operation_ids"], json!([]));
        let dir = root
            .path()
            .join(entry.directory())
            .join("artifacts/preview");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        drop(lock);
        let next = sweep_at(&registry, 2e9);
        assert_eq!(
            next["documents"][0]["pruned_operation_ids"],
            json!(["op_00000001"])
        );
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    }

    #[test]
    fn startup_empty_root_is_read_only_and_not_a_failure() {
        let root = tempfile::tempdir().unwrap();
        let registry = Registry {
            workspace: Workspace {
                roots: vec![root.path().canonicalize().unwrap()],
                max_input: 100,
                max_output: 100,
            },
            entries: indexmap::IndexMap::new(),
        };
        let result = sweep_at(&registry, 2e9);
        assert_eq!(
            result,
            json!({"documents":[], "live_frames":[], "failures":0})
        );
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
    }

    #[test]
    fn startup_prunes_prior_session_without_registering_or_touching_drawings() {
        let (_root, registry, entry) = persisted_fixture();
        let directory = entry.directory();
        let result = sweep_at(&registry, 2e9);
        assert_eq!(result["failures"], 0);
        assert_eq!(result["documents"][0]["retained_count"], 50);
        assert_eq!(
            result["documents"][0]["pruned_snapshot_ids"]
                .as_array()
                .unwrap()
                .len(),
            10
        );
        assert_eq!(
            result["documents"][0]["pruned_operation_ids"],
            json!(["op_00000001"])
        );
        assert!(registry.entries.is_empty());
        for name in ["original.svg", "working/document.svg"] {
            assert_eq!(
                registry
                    .workspace
                    .read(0, &directory.join(name), 100)
                    .unwrap(),
                b"preserved drawing"
            );
        }
        let repeated = sweep_at(&registry, 2e9);
        assert_eq!(repeated["documents"][0]["pruned_snapshot_ids"], json!([]));
    }

    #[test]
    fn startup_skips_bad_and_linked_documents_but_continues_other_roots_and_frames() {
        use std::os::unix::fs::symlink;
        let (root, mut registry, _) = persisted_fixture();
        let external = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        std::fs::write(external.path().join("sentinel"), b"external drawing").unwrap();
        symlink(
            external.path(),
            root.path().join(".inkscape-mcp/documents/a_link"),
        )
        .unwrap();
        registry
            .workspace
            .write_new(
                0,
                Path::new(".inkscape-mcp/documents/a_bad/snapshots/index.json"),
                b"{broken",
            )
            .unwrap();
        registry
            .workspace
            .roots
            .push(other.path().canonicalize().unwrap());
        registry
            .workspace
            .write_new(
                1,
                Path::new(".inkscape-mcp/live/artifacts/live-view-old.png"),
                b"old frame",
            )
            .unwrap();
        registry
            .workspace
            .write_new(
                1,
                Path::new(".inkscape-mcp/live/artifacts/selection-export.png"),
                b"keep",
            )
            .unwrap();
        let result = sweep_at(&registry, 2e9);
        assert_eq!(result["failures"], 1);
        assert_eq!(result["documents"].as_array().unwrap().len(), 1);
        assert_eq!(result["documents"][0]["retained_count"], 50);
        assert_eq!(result["live_frames"][1]["pruned_frames"], 1);
        assert_eq!(
            std::fs::read(external.path().join("sentinel")).unwrap(),
            b"external drawing"
        );
        assert_eq!(
            registry
                .workspace
                .read(
                    1,
                    Path::new(".inkscape-mcp/live/artifacts/selection-export.png"),
                    100
                )
                .unwrap(),
            b"keep"
        );
        assert!(
            root.path()
                .join(".inkscape-mcp/documents/a_bad/snapshots/index.json")
                .is_file()
        );
    }

    #[test]
    fn keep_union_caps_and_bad_clock_match_reference() {
        let entries=(0..5).map(|i|json!({"snapshot_id":format!("snap_{i}"),"seq":i,"created_at":if i==0 {"bad"}else{"2000-01-01T00:00:00"},"size_bytes":10})).collect::<Vec<_>>();
        assert_eq!(
            selected(&entries, 2e9, 2, 1, -1, -1),
            HashSet::from(["snap_0".into(), "snap_3".into(), "snap_4".into()])
        );
        assert_eq!(
            selected(&entries, 2e9, 5, 0, 2, 10),
            HashSet::from(["snap_4".into()])
        );
        assert!(selected(&entries, 2e9, 5, 0, 0, -1).is_empty());
    }
}
