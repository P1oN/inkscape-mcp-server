//! Optional summaries of saved selections. No scanning, repair, or opening
//! paths supplied by a journal. An invalid link ends only its own chain.
use super::*;
use crate::update::{download::distribution_version, manager_app};
use std::{
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_SELECTIONS: usize = 4;
const RECORD_BYTES: u64 = 256 * 1024;

// Read the timestamp and bytes from the same regular file. Do not wait on
// special files, including a FIFO swapped in after the ancestry check.
pub(super) fn record(path: &Path, limit: u64) -> Option<(Vec<u8>, u64)> {
    guarded(path).ok()?;
    let expected = fs::symlink_metadata(path).ok()?;
    if !expected.is_file() || expected.nlink() != 1 || expected.len() > limit {
        return None;
    }
    #[cfg(target_os = "macos")]
    let no_follow = libc::O_NOFOLLOW_ANY;
    #[cfg(not(target_os = "macos"))]
    let no_follow = libc::O_NOFOLLOW;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(no_follow | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file()
        || meta.nlink() != 1
        || meta.dev() != expected.dev()
        || meta.ino() != expected.ino()
        || meta.len() != expected.len()
    {
        return None;
    }
    let modified = meta.modified().ok()?;
    if modified > SystemTime::now() {
        return None;
    }
    let mut bytes = Vec::new();
    (&file).take(meta.len()).read_to_end(&mut bytes).ok()?;
    let end = file.metadata().ok()?;
    if end.modified().ok()? != modified
        || end.nlink() != 1
        || bytes.len() as u64 != meta.len()
        || end.len() != meta.len()
    {
        return None;
    }
    Some((bytes, modified.duration_since(UNIX_EPOCH).ok()?.as_secs()))
}

// Only display numeric releases and familiar prerelease labels. Arbitrary
// local names, paths and untrusted prose never become UI text.
fn version(tag: &str) -> Option<String> {
    if tag.len() > 32 {
        return None;
    }
    let version = distribution_version(tag)?;
    let pre = version.pre.as_str();
    let (kind, serial) = pre.split_once('.').unwrap_or((pre, "0"));
    if !version.build.is_empty()
        || !matches!(kind, "" | "alpha" | "beta" | "rc")
        || serial.parse::<u32>().is_err()
    {
        return None;
    }
    Some(format!("v{version}"))
}

fn valid(pair: &Pair) -> bool {
    let runtime = &pair.runtime;
    identifier(&pair.tag)
        && runtime.format == FORMAT
        && identifier(&runtime.distribution_tag)
        && identifier(&runtime.build_id)
        && identifier(&runtime.source_revision)
        && runtime.asset.validate(512 * 1024 * 1024).is_ok()
        && pair.instructions.validate().is_ok()
}

fn runtime_label(pair: &Pair) -> String {
    let runtime = &pair.runtime;
    version(&runtime.distribution_tag).unwrap_or_else(|| {
        if runtime.build_id.len() == 16 && runtime.build_id.bytes().all(|b| b.is_ascii_hexdigit()) {
            format!("Build {}", &runtime.build_id[..8])
        } else {
            format!("SHA-256 {}", &runtime.asset.identity.sha256[..8])
        }
    })
}

fn instruction_label(pair: &Pair, origin: Option<&str>) -> String {
    let instructions = &pair.instructions;
    version(&instructions.version)
        .or_else(|| origin.and_then(version))
        .unwrap_or_else(|| {
            let label = &instructions.version;
            if label.len() == 40 && label.bytes().all(|b| b.is_ascii_hexdigit()) {
                format!("Revision {}", &label[..8])
            } else {
                format!("Text {}", &instructions.content_id[..8])
            }
        })
}

fn entry(component: &str, from: &str, to: &str, when: u64) -> Value {
    json!({"component":component, "from":from, "to":to, "when":when, "time_source":"record_modified"})
}

fn changes(
    rows: &mut Vec<Value>,
    selection: &Selector,
    when: u64,
    origins: Option<transaction::InstructionReleases>,
) {
    let current = &selection.current;
    let previous = selection.previous.as_ref();
    if previous.is_none_or(|old| old.runtime != current.runtime) {
        let from = previous
            .map(runtime_label)
            .unwrap_or_else(|| "Not installed".into());
        let to = runtime_label(current);
        if from != to {
            rows.push(entry("Runtime", &from, &to, when));
        }
    }
    if previous.is_none_or(|old| old.instructions != current.instructions) {
        let from = previous
            .map(|old| instruction_label(old, origins.as_ref().and_then(|o| o.before.as_deref())))
            .unwrap_or_else(|| "Not installed".into());
        let to = instruction_label(current, origins.as_ref().and_then(|o| o.after.as_deref()));
        if from != to {
            rows.push(entry("Instructions", &from, &to, when));
        }
    }
}

fn matches_selection(record: &Selector, selected: &Selector) -> bool {
    // A channel-only save can legitimately postdate the recorded selection.
    record.format == FORMAT
        && matches!(record.channel.as_str(), "stable" | "prerelease")
        && record.current == selected.current
        && record.previous == selected.previous
}

pub(super) fn wizard_record(root: &Path, selected: &Selector) -> Option<u64> {
    let (bytes, when) = record(&root.join("installation-last.json"), RECORD_BYTES)?;
    let plan: Prepared = serde_json::from_slice(&bytes).ok()?;
    let change = plan.changes.last()?;
    if plan.format != FORMAT
        || plan.retained.is_some()
        || plan.changes.len() > 32
        || uuid::Uuid::parse_str(&plan.id).is_err()
        || !matches_selection(&plan.selector, selected)
        || change.destination != root.join("active.json")
        || change.before.is_some() != selected.previous.is_some()
        || change.after != FileIdentity::of(&serde_json::to_vec_pretty(&plan.selector).ok()?)
    {
        return None;
    }
    Some(when)
}

fn selections(root: &Path, selected: &Selector, rows: &mut Vec<Value>) {
    let mut seen = BTreeSet::new();
    let mut current = selected.clone();
    for _ in 0..MAX_SELECTIONS {
        if !valid(&current.current) || current.previous.as_ref().is_some_and(|p| !valid(p)) {
            break;
        }
        let key = transaction::record_name(&current.current);
        if !seen.insert(key.clone()) {
            break;
        }
        let path = root.join("history").join(format!("{key}.json"));
        let next = record(&path, RECORD_BYTES).and_then(|(bytes, when)| {
            let journal: transaction::Journal = serde_json::from_slice(&bytes).ok()?;
            (journal.format == FORMAT
                && uuid::Uuid::parse_str(&journal.id).is_ok()
                && journal.skills.len() <= 2
                && journal.before.format == FORMAT
                && matches!(journal.before.channel.as_str(), "stable" | "prerelease")
                && matches_selection(&journal.after, &current)
                && Some(&journal.before.current) == current.previous.as_ref())
            .then_some((journal, when))
        });
        let Some((journal, when)) = next else {
            if let Some(when) = wizard_record(root, &current) {
                changes(rows, &current, when, None);
            }
            break;
        };
        let origin = root
            .join("backups")
            .join(&journal.id)
            .join("instruction-releases.json");
        let origins = record(&origin, 4096)
            .and_then(|(bytes, _)| transaction::instruction_origins(&journal, &bytes).ok());
        changes(rows, &current, when, origins);
        current = journal.before;
    }
}

pub(super) fn recent(root: &Path, selected: Option<&Selector>) -> Value {
    let mut rows = Vec::new();
    if let Some(selected) = selected {
        selections(root, selected, &mut rows);
    }
    if let Some((bytes, when)) = record(&root.join("manager-last.json"), 512 * 1024)
        && let Some((prior_hash, tag)) = manager_app::saved_update(root, &bytes)
        && let Some(to) = version(&tag)
    {
        rows.push(entry(
            "Manager",
            &format!("SHA-256 {}", &prior_hash[..8]),
            &to,
            when,
        ));
    }
    // Inspection holds no write lock. A transaction may have started after
    // the initial recovery check or changed active.json while we read links.
    if !rows.is_empty() && !unchanged(root, selected) {
        return json!([]);
    }
    rows.sort_by_key(|row| std::cmp::Reverse(row["when"].as_u64()));
    Value::Array(rows)
}

fn unchanged(root: &Path, selected: Option<&Selector>) -> bool {
    let absent = |name: &str| matches!(fs::symlink_metadata(root.join(name)), Err(e) if e.kind() == std::io::ErrorKind::NotFound);
    let same = match selected {
        Some(expected) => {
            record(&root.join("active.json"), 128 * 1024)
                .and_then(|(bytes, _)| serde_json::from_slice::<Selector>(&bytes).ok())
                .as_ref()
                == Some(expected)
        }
        None => absent("active.json"),
    };
    same && absent("installation-journal.json")
        && absent("transaction.json")
        && absent("manager-journal.json")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn save(root: &Path, selector: &Selector, pair: Pair, when: u64) -> (Selector, PathBuf) {
        let updated = Selector {
            format: FORMAT,
            current: pair,
            previous: Some(selector.current.clone()),
            channel: selector.channel.clone(),
        };
        let journal = transaction::Journal {
            format: FORMAT,
            id: uuid::Uuid::new_v4().to_string(),
            before: selector.clone(),
            after: updated.clone(),
            skills: vec![],
        };
        let key = transaction::record_name(&updated.current);
        let path = root.join("history").join(format!("{key}.json"));
        write_json(&path, &journal).unwrap();
        fs::File::open(&path)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs(when))
            .unwrap();
        (updated, path)
    }

    #[test]
    fn selected_component_records_show_origins_and_file_times_without_private_data() {
        let (_temp, root, mut plan, _) = super::super::tests::journal();
        mkdir(&root.join("history")).unwrap();
        plan.id = uuid::Uuid::new_v4().to_string();
        plan.selector.current.runtime.distribution_tag = "v1.0.0".into();
        plan.selector.current.instructions.version = "v1.1.0".into();
        let first = plan.selector.clone();
        plan.changes.last_mut().unwrap().after =
            FileIdentity::of(&serde_json::to_vec_pretty(&first).unwrap());
        let install = root.join("installation-last.json");
        write_json(&install, &plan).unwrap();
        fs::File::open(&install)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs(123))
            .unwrap();
        let mut runtime = first.current.clone();
        runtime.runtime.distribution_tag = "v1.2.0".into();
        runtime.tag = "v1.2.0".into();
        let (second, _) = save(&root, &first, runtime, 456);
        let mut text = second.current.clone();
        text.instructions.version = "a".repeat(40);
        text.tag = "v1.3.0-beta.1".into();
        let (mut third, path) = save(&root, &second, text, 789);
        let journal: transaction::Journal = crate::update::storage::json(&path).unwrap();
        let backup = root.join("backups").join(&journal.id);
        mkdir(&backup).unwrap();
        let origin = backup.join("instruction-releases.json");
        write_json(
            &origin,
            &json!({
                "format":FORMAT, "transaction":journal.id,
                "before_pair":transaction::record_name(&second.current),
                "after_pair":transaction::record_name(&third.current),
                "before":"v1.1.0", "after":"v1.3.0-beta.1"
            }),
        )
        .unwrap();
        third.channel = "prerelease".into();
        fs::remove_file(root.join("installation-journal.json")).unwrap();
        write_json(&root.join("active.json"), &third).unwrap();
        let before = inventory(&root, 1024 * 1024).unwrap();
        let rows = recent(&root, Some(&third));
        assert_eq!(inventory(&root, 1024 * 1024).unwrap(), before);
        assert_eq!(
            rows,
            json!([
                {"component":"Instructions","from":"v1.1.0","to":"v1.3.0-beta.1","when":789,"time_source":"record_modified"},
                entry("Runtime", "v1.0.0", "v1.2.0", 456),
                entry("Runtime", "Not installed", "v1.0.0", 123),
                entry("Instructions", "Not installed", "v1.1.0", 123)
            ])
        );
        write(&origin, b"damaged origin").unwrap();
        assert_eq!(recent(&root, Some(&third))[0]["to"], "Revision aaaaaaaa");
        third.previous = None;
        write_json(&root.join("active.json"), &third).unwrap();
        assert_eq!(recent(&root, Some(&third)), json!([]));
        assert!(version("v1.2.3-private-credential").is_none());
        assert!(version("v1.2.3+secret").is_none());
    }

    #[test]
    fn concurrent_journal_or_changed_selector_hides_unconfirmed_rows() {
        let (_temp, root, plan, _) = super::super::tests::journal();
        mkdir(&root.join("history")).unwrap();
        let mut next = plan.selector.current.clone();
        next.runtime.distribution_tag = "v1.0.1".into();
        let (selected, _) = save(&root, &plan.selector, next, 1);
        write_json(&root.join("active.json"), &selected).unwrap();
        for name in [
            "installation-journal.json",
            "transaction.json",
            "manager-journal.json",
        ] {
            write(&root.join(name), b"pending").unwrap();
            assert_eq!(recent(&root, Some(&selected)), json!([]));
            fs::remove_file(root.join(name)).unwrap();
            assert_eq!(recent(&root, Some(&selected))[0]["to"], "v1.0.1");
        }
        write_json(&root.join("active.json"), &plan.selector).unwrap();
        assert_eq!(recent(&root, Some(&selected)), json!([]));
    }

    #[test]
    fn rollback_cycles_and_long_chains_are_bounded_and_untrusted_files_stop_reading() {
        let (_temp, root, plan, _) = super::super::tests::journal();
        mkdir(&root.join("history")).unwrap();
        fs::remove_file(root.join("installation-journal.json")).unwrap();
        let mut selected = plan.selector;
        let mut last = PathBuf::new();
        for n in 1..=8 {
            let mut next = selected.current.clone();
            next.runtime.distribution_tag = format!("v1.0.{n}");
            (selected, last) = save(&root, &selected, next, n);
        }
        write_json(&root.join("active.json"), &selected).unwrap();
        assert_eq!(
            recent(&root, Some(&selected)).as_array().unwrap().len(),
            MAX_SELECTIONS
        );
        let (rollback, _) = save(&root, &selected, selected.previous.clone().unwrap(), 9);
        let (again, _) = save(&root, &rollback, selected.current.clone(), 10);
        write_json(&root.join("active.json"), &again).unwrap();
        let rows = recent(&root, Some(&again));
        assert_eq!(rows.as_array().unwrap().len(), 2);
        assert_eq!(rows[1], entry("Runtime", "v1.0.8", "v1.0.7", 9));

        let held = root.join("private");
        fs::rename(&last, &held).unwrap();
        std::os::unix::fs::symlink(&held, &last).unwrap();
        assert_eq!(recent(&root, Some(&again)), json!([]));
        fs::remove_file(&last).unwrap();
        fs::hard_link(&held, &last).unwrap();
        assert_eq!(recent(&root, Some(&again)), json!([]));
        fs::remove_file(&last).unwrap();
        let name = std::ffi::CString::new(last.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: name is the live, NUL-terminated path of an owned temporary fixture.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        assert_eq!(recent(&root, Some(&again)), json!([]));
        fs::remove_file(&last).unwrap();
        write(&last, b"bad json").unwrap();
        assert_eq!(recent(&root, Some(&again)), json!([]));
        write(&last, &vec![b' '; RECORD_BYTES as usize + 1]).unwrap();
        assert!(record(&last, RECORD_BYTES).is_none());
        fs::rename(&held, &last).unwrap();
        assert_eq!(recent(&root, Some(&again)), rows);
        fs::rename(root.join("history"), root.join("hidden")).unwrap();
        std::os::unix::fs::symlink(root.join("hidden"), root.join("history")).unwrap();
        assert_eq!(recent(&root, Some(&again)), json!([]));
    }
}
