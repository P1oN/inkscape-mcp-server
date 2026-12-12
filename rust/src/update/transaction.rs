//! Durable multi-location skill/selector transaction. Interrupted operations restore the old pair.
use super::{
    install::*,
    instructions::{guarded, read},
    manifests::*,
    storage::*,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkillChange {
    pub destination: PathBuf,
    pub before: BTreeMap<String, FileIdentity>,
    pub after: BTreeMap<String, FileIdentity>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Journal {
    pub format: u32,
    pub id: String,
    pub before: Selector,
    pub after: Selector,
    pub skills: Vec<SkillChange>,
}
fn transaction_path(root: &Path, id: &str) -> Result<PathBuf> {
    if !identifier(id) {
        return Err("invalid transaction identity".into());
    }
    Ok(root.join("backups").join(id))
}
fn move_path(source: &Path, target: &Path) -> Result<()> {
    guarded(source)?;
    guarded(target.parent().ok_or("missing move parent")?)?;
    if target.exists() || target.is_symlink() {
        return Err("transaction destination occupied".into());
    }
    fs::rename(source, target).map_err(|e| e.to_string())?;
    sync_dir(source.parent().unwrap())?;
    sync_dir(target.parent().unwrap())
}
pub(super) fn record_name(pair: &Pair) -> String {
    FileIdentity::of(&serde_json::to_vec(pair).unwrap()).sha256
}

// Instruction labels from CI are commit hashes. A runtime-only update changes
// Pair.tag without changing those instructions. Follow only matching, committed
// selections, with a hard bound even if rollback has made the history cyclic.
pub(super) fn instruction_release(root: &Path, before: &Selector) -> Result<Option<String>> {
    let version = &before.current.instructions.version;
    if super::download::distribution_version(version).is_some() {
        return Ok(Some(version.clone()));
    }
    if let Some(source) = recorded_instruction_releases(root, before)? {
        return Ok(source.after);
    }
    let mut current = before.current.clone();
    let mut previous = before.previous.clone();
    let mut visited = std::collections::BTreeSet::new();
    while let Some(old) = previous {
        let key = record_name(&old);
        if visited.len() >= 16 || !visited.insert(key.clone()) {
            return Ok(None);
        }
        let path = root.join("history").join(format!("{key}.json"));
        if !path.try_exists().map_err(|e| e.to_string())? && !path.is_symlink() {
            // The original offline installation has no component transaction.
            return Ok(Some(if old.instructions == current.instructions {
                old.tag
            } else {
                current.tag
            }));
        }
        let record: Journal = super::storage::json(&path)?;
        if record.format != FORMAT || record.after.current != old {
            return Ok(None);
        }
        if record.before.current == current {
            // We rolled back to the pair preceding this update. Its older
            // predecessor is in the original transaction's before snapshot.
            previous = record.before.previous;
        } else if old.instructions == current.instructions {
            current = old;
            previous = Some(record.before.current);
        } else {
            break;
        }
    }
    Ok(Some(current.tag))
}

// Keep the format-1 selector and journal readable by existing launchers. Only
// published history can reference these transaction-local instruction origins.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct InstructionReleases {
    format: u32,
    transaction: String,
    before_pair: String,
    after_pair: String,
    pub(super) before: Option<String>,
    pub(super) after: Option<String>,
}

fn recorded_instruction_releases(
    root: &Path,
    selected: &Selector,
) -> Result<Option<InstructionReleases>> {
    let Some(previous) = &selected.previous else {
        return Ok(None);
    };
    let key = record_name(&selected.current);
    let path = root.join("history").join(format!("{key}.json"));
    if !path.try_exists().map_err(|e| e.to_string())? && !path.is_symlink() {
        return Ok(None);
    }
    let journal: Journal = json(&path)?;
    if journal.format != FORMAT
        || journal.after.current != selected.current
        || journal.after.previous != selected.previous
        || journal.before.current != *previous
    {
        return Ok(None);
    }
    read_instruction_releases(root, &journal)
}

fn read_instruction_releases(
    root: &Path,
    journal: &Journal,
) -> Result<Option<InstructionReleases>> {
    let path = transaction_path(root, &journal.id)?.join("instruction-releases.json");
    if !path.try_exists().map_err(|e| e.to_string())? && !path.is_symlink() {
        return Ok(None);
    }
    instruction_origins(journal, &read(&path, 4096)?).map(Some)
}

pub(super) fn instruction_origins(journal: &Journal, bytes: &[u8]) -> Result<InstructionReleases> {
    let sources: InstructionReleases = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if sources.format != FORMAT
        || sources.transaction != journal.id
        || sources.before_pair != record_name(&journal.before.current)
        || sources.after_pair != record_name(&journal.after.current)
        || sources
            .before
            .as_deref()
            .is_some_and(|tag| !identifier(tag))
        || sources.after.as_deref().is_some_and(|tag| !identifier(tag))
    {
        return Err("instruction origins do not match the selected update".into());
    }
    Ok(sources)
}

fn save_instruction_releases(
    root: &Path,
    journal: &Journal,
    restore: Option<&Journal>,
) -> Result<()> {
    let (before, after) = if let Some(original) = restore {
        if let Some(saved) = read_instruction_releases(root, original)? {
            (saved.after, saved.before)
        } else {
            (
                instruction_release(root, &journal.before)?,
                instruction_release(root, &original.before)?,
            )
        }
    } else {
        let before = instruction_release(root, &journal.before)?;
        let after = if journal.before.current.instructions == journal.after.current.instructions {
            before.clone()
        } else {
            Some(journal.after.current.tag.clone())
        };
        (before, after)
    };
    let record = InstructionReleases {
        format: FORMAT,
        transaction: journal.id.clone(),
        before_pair: record_name(&journal.before.current),
        after_pair: record_name(&journal.after.current),
        before,
        after,
    };
    write_json(
        &transaction_path(root, &journal.id)?.join("instruction-releases.json"),
        &record,
    )
}
fn validate_journal(root: &Path, journal: &Journal, settings: &Settings) -> Result<PathBuf> {
    if journal.format != FORMAT
        || journal.skills.len() > 2
        || journal
            .skills
            .iter()
            .any(|s| !settings.skills.contains(&s.destination))
    {
        return Err("invalid update journal; recover installation manually".into());
    }
    let base = transaction_path(root, &journal.id)?;
    guarded(&base)?;
    for (i, skill) in journal.skills.iter().enumerate() {
        for files in [&skill.before, &skill.after] {
            if files.len() > 4096
                || files.iter().any(|(p, id)| {
                    !managed_relative(p) || (id.bytes > 8 * 1024 * 1024 || !hash(&id.sha256))
                })
            {
                return Err("invalid skill journal inventory".into());
            }
        }
        guarded(skill.destination.parent().ok_or("skill parent missing")?)?;
        for name in [format!("old-{i}"), format!("new-{i}")] {
            if base.join(&name).exists() {
                guarded(&base.join(name))?;
            }
        }
    }
    Ok(base)
}
pub fn recover(root: &Path, settings: &Settings) -> Result<bool> {
    let path = root.join("transaction.json");
    if !path.exists() && !path.is_symlink() {
        return Ok(false);
    }
    let journal: Journal = json(&path)?;
    let base = validate_journal(root, &journal, settings)?;
    let current = selector(root)?;
    if current != journal.before && current != journal.after {
        return Err("selector changed after interrupted update; manual recovery required".into());
    }
    // Preflight all recovery inputs before moving a skill or changing the selector.
    let selector_backup = base.join("selector-before.json");
    if current != journal.before && json::<Selector>(&selector_backup)? != journal.before {
        return Err("recovery selector backup differs".into());
    }
    for (i, skill) in journal.skills.iter().enumerate() {
        let old = base.join(format!("old-{i}"));
        let actual = if skill.destination.exists() || skill.destination.is_symlink() {
            let actual = inventory(&skill.destination, 16 * 1024 * 1024)?;
            if actual != skill.before && actual != skill.after {
                return Err(format!(
                    "skill edited after interrupted update; preserved at {}; restore from {} manually",
                    skill.destination.display(),
                    base.display()
                ));
            }
            Some(actual)
        } else {
            None
        };
        if old.exists() || old.is_symlink() {
            if inventory(&old, 16 * 1024 * 1024)? != skill.before {
                return Err("transaction backup changed".into());
            }
            if actual.is_some() {
                guarded(&skill.destination)?;
                let interrupted = base.join(format!("interrupted-{i}"));
                if interrupted.try_exists().map_err(|e| e.to_string())? || interrupted.is_symlink()
                {
                    return Err("transaction destination occupied".into());
                }
            }
        } else if actual.as_ref() != Some(&skill.before) {
            return Err("missing recovery skill backup".into());
        }
    }
    for (i, skill) in journal.skills.iter().enumerate().rev() {
        let old = base.join(format!("old-{i}"));
        if old.exists() {
            if skill.destination.exists() {
                move_path(&skill.destination, &base.join(format!("interrupted-{i}")))?;
            }
            move_path(&old, &skill.destination)?;
        } else if !skill.destination.exists()
            || inventory(&skill.destination, 16 * 1024 * 1024)? != skill.before
        {
            return Err("missing recovery skill backup".into());
        }
    }
    if current != journal.before {
        fs::rename(selector_backup, root.join("active.json")).map_err(|e| e.to_string())?;
        sync_dir(root)?;
    }
    fs::remove_file(path).map_err(|e| e.to_string())?;
    sync_dir(root)?;
    Ok(true)
}
pub(crate) fn prepare_skill(
    root: &Path,
    base: &Path,
    index: usize,
    path: &Path,
    pair: &Pair,
    settings: &Settings,
) -> Result<SkillChange> {
    let before = inventory(path, 16 * 1024 * 1024)?;
    if !before.contains_key(".inkscape-mcp-owner") {
        return Err("skill is not managed; preserve it and migrate its baseline first".into());
    }
    let owner = String::from_utf8(read(&path.join(".inkscape-mcp-owner"), 8192)?)
        .map_err(|e| e.to_string())?;
    if owner.trim() != root.to_string_lossy()
        && owner.trim() != settings.legacy_skill_owner.to_string_lossy()
    {
        return Err("skill ownership changed; preserved".into());
    }
    let staged = base.join(format!("new-{index}"));
    copy_tree(path, &staged, 16 * 1024 * 1024)?;
    let instructions = instruction_path(root, pair)?;
    for name in ["SKILL.md", "agents/openai.yaml"] {
        let old = read(&path.join(".inkscape-mcp-upstream").join(name), 256 * 1024)?;
        let local = read(&path.join(name), 256 * 1024)?;
        let upstream = read(
            &instructions.join("skills/inkscape-mcp").join(name),
            256 * 1024,
        )?;
        let merged = if local == old {
            upstream.clone()
        } else if upstream == old || upstream == local {
            local
        } else {
            // Fixed merge utility, never an artifact-provided executable or script.
            let incoming = base.join(format!("incoming-{index}"));
            let local_input = base.join(format!("local-input-{index}"));
            let baseline_input = base.join(format!("baseline-input-{index}"));
            write(&local_input, &local)?;
            write(&baseline_input, &old)?;
            write(&incoming, &upstream)?;
            let output = Command::new("/usr/bin/diff3")
                .args(["-m", "--"])
                .arg(local_input)
                .arg(baseline_input)
                .arg(&incoming)
                .output()
                .map_err(|e| e.to_string())?;
            if output.stdout.len() > 512 * 1024 {
                return Err("skill merge exceeds byte limit".into());
            }
            if !output.status.success() {
                write(&staged.join(name), &output.stdout)?;
                return Err(format!(
                    "skill merge conflict; active installation preserved. Proposal: {}",
                    staged.display()
                ));
            }
            output.stdout
        };
        write(&staged.join(name), &merged)?;
        write(&staged.join(".inkscape-mcp-upstream").join(name), &upstream)?;
    }
    write(
        &staged.join(".inkscape-mcp-owner"),
        root.to_str().ok_or("invalid installation path")?.as_bytes(),
    )?;
    let after = inventory(&staged, 16 * 1024 * 1024)?;
    Ok(SkillChange {
        destination: path.into(),
        before,
        after,
    })
}
#[derive(Debug, Default)]
pub struct Activation {
    pub changed: bool,
    pub skills_changed: bool,
    pub skipped_skills: Vec<PathBuf>,
}
pub fn activate(
    root: &Path,
    before: Selector,
    after: Selector,
    settings: &Settings,
    restore: Option<&Journal>,
) -> Result<Activation> {
    if before == after {
        return Ok(Activation::default());
    }
    probe(root, &after.current, settings)?;
    let id = uuid::Uuid::new_v4().to_string();
    let base = transaction_path(root, &id)?;
    mkdir(&base)?;
    let mut skills = Vec::new();
    let mut skipped_skills = Vec::new();
    if before.current.instructions.content_id != after.current.instructions.content_id
        || restore.is_some()
    {
        for path in &settings.skills {
            if !path.try_exists().map_err(|e| e.to_string())? && !path.is_symlink() {
                skipped_skills.push(path.clone());
                continue;
            }
            // Journal indices must stay dense even when earlier destinations were removed.
            let i = skills.len();
            if let Some(restore) = restore {
                let Some(old) = restore.skills.iter().position(|s| &s.destination == path) else {
                    // A skill recreated since a skipped update is not ours to roll back.
                    skipped_skills.push(path.clone());
                    continue;
                };
                let entry = &restore.skills[old];
                let current = inventory(path, 16 * 1024 * 1024)?;
                if current != entry.after {
                    return Err(format!(
                        "skill edited since update; rollback refuses to overwrite {}",
                        path.display()
                    ));
                }
                let saved = transaction_path(root, &restore.id)?.join(format!("old-{old}"));
                if inventory(&saved, 16 * 1024 * 1024)? != entry.before {
                    return Err("rollback backup changed".into());
                }
                copy_tree(&saved, &base.join(format!("new-{i}")), 16 * 1024 * 1024)?;
                skills.push(SkillChange {
                    destination: path.clone(),
                    before: current,
                    after: entry.before.clone(),
                });
            } else {
                skills.push(prepare_skill(
                    root,
                    &base,
                    i,
                    path,
                    &after.current,
                    settings,
                )?);
            }
        }
    }
    let journal = Journal {
        format: FORMAT,
        id,
        before,
        after,
        skills,
    };
    write_json(&base.join("selector-before.json"), &journal.before)?;
    write_json(&base.join("selector-after.json"), &journal.after)?;
    save_instruction_releases(root, &journal, restore)?;
    // Inventory recheck after preparation; no write has occurred in skill discovery yet.
    if selector(root)? != journal.before {
        return Err("installation changed while staging".into());
    }
    for skill in &journal.skills {
        if inventory(&skill.destination, 16 * 1024 * 1024)? != skill.before {
            return Err("skill changed while preparing update".into());
        }
    }
    write_json(&root.join("transaction.json"), &journal)?;
    let result = (|| {
        for (i, skill) in journal.skills.iter().enumerate() {
            move_path(&skill.destination, &base.join(format!("old-{i}")))?;
            move_path(&base.join(format!("new-{i}")), &skill.destination)?;
        }
        fs::rename(base.join("selector-after.json"), root.join("active.json"))
            .map_err(|e| e.to_string())?;
        sync_dir(root)?;
        write_json(
            &root
                .join("history")
                .join(format!("{}.json", record_name(&journal.after.current))),
            &journal,
        )?;
        fs::remove_file(root.join("transaction.json")).map_err(|e| e.to_string())?;
        sync_dir(root)?;
        Ok(Activation {
            changed: true,
            skills_changed: !journal.skills.is_empty(),
            skipped_skills,
        })
    })();
    if result.is_err() {
        recover(root, settings).map_err(|e| format!("update failed; recovery required: {e}"))?;
    }
    result
}
pub fn rollback(root: &Path, settings: &Settings) -> Result<Activation> {
    let before = selector(root)?;
    let pair = before
        .previous
        .clone()
        .ok_or("no preceding compatible installation")?;
    let record: Journal = json(
        &root
            .join("history")
            .join(format!("{}.json", record_name(&before.current))),
    )?;
    if record.after.current != before.current || record.before.current != pair {
        return Err("rollback record differs from selected pair".into());
    }
    let after = Selector {
        format: FORMAT,
        current: pair,
        previous: Some(before.current.clone()),
        channel: record.before.channel.clone(),
    };
    // Only restore destinations actually changed by the selected update.
    activate(root, before, after, settings, Some(&record))
}

#[cfg(test)]
mod instruction_release_tests {
    use super::super::instructions;
    use super::*;
    use serde_json::{Value, json};
    #[test]
    fn runtime_changes_and_rollback_do_not_relabel_opaque_instructions() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        mkdir(&root.join("history")).unwrap();
        let pair = |tag: &str| Pair {
            tag: tag.into(),
            runtime: RuntimeManifest {
                format: FORMAT,
                distribution_tag: tag.into(),
                build_id: tag.into(),
                source_revision: "unknown".into(),
                os: "macos".into(),
                architecture: "aarch64".into(),
                minimum_os_major: 15,
                text_interface: TEXT_INTERFACE,
                helper_protocol: HELPER_PROTOCOL,
                launcher_minimum: 1,
                asset: super::super::manager_release::fixture_manifest().asset,
            },
            instructions: instructions::manifest(&"a".repeat(40), &instructions::default_files()),
        };
        let original = Selector {
            format: FORMAT,
            current: pair("v1.2.0-beta.1"),
            previous: None,
            channel: "prerelease".into(),
        };
        let publish = |before: &Selector, current: Pair| {
            let after = Selector {
                current,
                previous: Some(before.current.clone()),
                ..before.clone()
            };
            let record = Journal {
                format: FORMAT,
                id: "test".into(),
                before: before.clone(),
                after: after.clone(),
                skills: vec![],
            };
            let name = record_name(&after.current);
            write_json(&root.join("history").join(format!("{name}.json")), &record).unwrap();
            after
        };
        let first = publish(&original, pair("v1.0.0"));
        let second = publish(&first, pair("v1.1.0"));
        assert_eq!(
            instruction_release(&root, &second).unwrap(),
            Some(original.current.tag.clone())
        );
        // A later text update followed by rollback also restores the origin
        // of the older text, even though the predecessor now has other bytes.
        let mut changed_text = second.current.clone();
        changed_text.tag = "v1.3.0".into();
        let mut files = instructions::default_files();
        files
            .get_mut("initialize.txt")
            .unwrap()
            .extend_from_slice(b"\nOther text\n");
        changed_text.instructions = instructions::manifest(&"b".repeat(40), &files);
        let later = publish(&second, changed_text);
        let reverted = publish(&later, second.current.clone());
        let restored = instruction_release(&root, &reverted).unwrap();
        assert_eq!(restored.as_deref(), Some("v1.2.0-beta.1"));
        let second = publish(&first, pair("v1.1.0"));
        let rolled_back = publish(&second, first.current.clone());
        for selection in [&original, &first, &rolled_back] {
            assert_eq!(
                instruction_release(&root, selection).unwrap(),
                Some(original.current.tag.clone())
            );
        }
        // Repeated toggles can overwrite both original history entries. Do
        // not guess an origin or offer an implicit downgrade in that case.
        let toggled = publish(&rolled_back, second.current.clone());
        let unknown = instruction_release(&root, &toggled).unwrap();
        assert_eq!(unknown, None);

        // New updates preserve both origins. More than sixteen runtime
        // changes and repeated rollback therefore need no history traversal.
        let publish_with_origins = |before: &Selector, current: Pair, restore: Option<&Journal>| {
            let record = Journal {
                format: FORMAT,
                id: uuid::Uuid::new_v4().to_string(),
                before: before.clone(),
                after: Selector {
                    current,
                    previous: Some(before.current.clone()),
                    ..before.clone()
                },
                skills: vec![],
            };
            mkdir(&root.join("backups").join(&record.id)).unwrap();
            save_instruction_releases(&root, &record, restore).unwrap();
            let key = record_name(&record.after.current);
            write_json(&root.join("history").join(format!("{key}.json")), &record).unwrap();
            record
        };
        let mut selected = original.clone();
        for i in 1..=20 {
            selected = publish_with_origins(&selected, pair(&format!("v2.0.{i}")), None).after;
        }
        assert_eq!(
            instruction_release(&root, &selected).unwrap(),
            Some(original.current.tag.clone())
        );
        let mut newer = selected.current.clone();
        newer.instructions = later.current.instructions;
        newer.tag = "v3.0.0".into();
        let mut last = publish_with_origins(&selected, newer, None);
        for expected in ["v1.2.0-beta.1", "v3.0.0", "v1.2.0-beta.1"] {
            last = publish_with_origins(&last.after, last.before.current.clone(), Some(&last));
            assert_eq!(
                instruction_release(&root, &last.after).unwrap().as_deref(),
                Some(expected)
            );
        }
        let path = root
            .join("backups")
            .join(&last.id)
            .join("instruction-releases.json");
        let mut damaged: Value = super::super::storage::json(&path).unwrap();
        damaged["transaction"] = json!("different");
        write_json(&path, &damaged).unwrap();
        assert!(instruction_release(&root, &last.after).is_err());
    }
}
