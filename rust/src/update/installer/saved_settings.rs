//! A later confirmed workspace change supersedes the wizard's saved settings,
//! but it does not authorize reverting unrelated client or skill changes.
use super::*;

// Keep the original wizard plan and its backups byte-for-byte intact. Like
// component history, a save is looked up by exact identity, never by scanning.
fn evidence(
    root: &Path,
    wizard: FileIdentity,
    active: FileIdentity,
    settings: &FileIdentity,
    mode: u32,
) -> Result<(PathBuf, Vec<u8>)> {
    let bytes = serde_json::to_vec(&json!({
        "format":1,"kind":"saved-settings","wizard":wizard,
        "active":active,"settings":settings,"mode":mode
    }))
    .map_err(|e| e.to_string())?;
    let digest = FileIdentity::of(&bytes).sha256;
    Ok((root.join("history").join(format!("{digest}.json")), bytes))
}

pub(super) fn record(root: &Path, plan: &Prepared) -> Result<()> {
    let Some(change) = plan
        .changes
        .iter()
        .find(|c| c.destination == root.join("settings.json"))
    else {
        return Ok(());
    };
    let Some(wizard) = optional(&root.join("installation-last.json"))? else {
        return Ok(());
    };
    let active = optional(&root.join("active.json"))?.ok_or(UNAVAILABLE)?;
    if selector(root)? != plan.selector || change.state(root)? != ChangeState::Published {
        return Err("Installation changed while saving settings.".into());
    }
    let (path, bytes) = evidence(root, wizard, active, &change.after, change.mode)?;
    mkdir(path.parent().unwrap())?;
    if present(&path) {
        if read(&path, 4096)? != bytes {
            return Err(
                "Unrecognized settings history record. Existing files were preserved.".into(),
            );
        }
        return Ok(());
    }
    write(&path, &bytes)
}

pub(super) fn reviewed(root: &Path) -> Result<Settings> {
    let conflict = "installation changed since wizard upgrade; rollback preserves later edits";
    let path = root.join("settings.json");
    let settings = read(&path, 2 * 1024 * 1024)?;
    let (record, expected) = evidence(
        root,
        optional(&root.join("installation-last.json"))?.ok_or(conflict)?,
        optional(&root.join("active.json"))?.ok_or(conflict)?,
        &FileIdentity::of(&settings),
        file_mode(&path)?,
    )?;
    if history::record(&record, 4096).is_none_or(|(bytes, _)| bytes != expected) {
        return Err(conflict.into());
    }
    let current: Settings = serde_json::from_slice(&settings).map_err(|_| conflict)?;
    current.validate()?;
    Ok(current)
}

pub(super) fn rollback(root: &Path, before: Selector) -> Result<Value> {
    let settings = reviewed(root)?;
    let previous = before.previous.clone().ok_or(UNAVAILABLE)?;
    validate_pair(root, &previous)?;
    if launcher_needs_repair(&installation_report(root, &before)) {
        return Err("Repair the installed launcher before rolling back components.".into());
    }
    let after = Selector {
        format: FORMAT,
        current: previous,
        previous: Some(before.current.clone()),
        channel: before.channel.clone(),
    };
    // The normal component transaction probes the old pair against today's
    // settings before publication and preserves the current launcher and clients.
    let activation = transaction::restore_components(root, before, after, &settings)?;
    let mut result = installation_report(root, &selector(root)?);
    result["changed"] = json!(activation.changed);
    result["client_reconnect_required"] = json!(activation.changed);
    result["skill_reload_required"] = json!(activation.skills_changed);
    result["skipped_skills"] = json!(activation.skipped_skills);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_matching_save_can_supersede_wizard_settings_and_other_conflicts_still_veto() {
        let (_temp, root, mut plan, base) = super::super::tests::journal();
        fs::remove_file(root.join("installation-journal.json")).unwrap();
        let home = root.parent().unwrap();
        let active = root.join("active.json");
        let settings = root.join("settings.json");
        let bootstrap = root.join("bootstrap.json");
        let wizard = root.join("installation-last.json");
        let saved = |folder: &str| {
            serde_json::to_vec(&json!({
            "format":1, "skills":[], "legacy_skill_owner":root,
            "environment":{"PATH":home.join("engine"), "INKSCAPE_MCP_WORKSPACE_ROOTS":home.join(folder),
                "INKSCAPE_MCP_LIVE_ENABLED":"false","INKSCAPE_MCP_ENGINE_MODE":"shell"}
        })).unwrap()
        };
        write(&settings, &saved("previous")).unwrap();
        write_json(&active, &plan.selector).unwrap();
        plan.selector.previous = Some(plan.selector.current.clone());
        plan.selector.current.tag = "newer".into();
        plan.changes.clear();
        for (file, bytes) in [
            (&settings, saved("upgrade")),
            (&bootstrap, b"installed launcher".to_vec()),
            (&active, serde_json::to_vec_pretty(&plan.selector).unwrap()),
        ] {
            add(&root, &base, &mut plan.changes, file.clone(), &bytes, false).unwrap();
            write(file, &bytes).unwrap();
        }
        write_json(&wizard, &plan).unwrap();
        let wizard_before = fs::read(&wizard).unwrap();
        let after_save = saved("save-settings");
        let save = root.join("backups/save");
        mkdir(&save).unwrap();
        plan.changes.clear();
        add(
            &root,
            &save,
            &mut plan.changes,
            settings.clone(),
            &after_save,
            false,
        )
        .unwrap();
        write(&settings, &after_save).unwrap();
        assert!(reviewed(&root).is_err());
        assert!(
            rollback_if_selected(&root)
                .unwrap_err()
                .contains("later edits")
        );
        record(&root, &plan).unwrap();
        record(&root, &plan).unwrap();
        assert_eq!(
            reviewed(&root).unwrap(),
            serde_json::from_slice(&after_save).unwrap()
        );
        assert_eq!(fs::read(&wizard).unwrap(), wizard_before);
        write(&settings, &saved("unreviewed")).unwrap();
        assert!(
            rollback_if_selected(&root)
                .unwrap_err()
                .contains("later edits")
        );
        apply_file(&settings, &after_save, 0o400).unwrap();
        assert!(reviewed(&root).is_err());
        apply_file(&settings, &after_save, 0o600).unwrap();
        write(&bootstrap, b"foreign bytes").unwrap();
        assert!(
            rollback_if_selected(&root)
                .unwrap_err()
                .contains("later edits")
        );
        assert_eq!(fs::read(&bootstrap).unwrap(), b"foreign bytes");
        assert_eq!(fs::read(&settings).unwrap(), after_save);
        assert_eq!(selector(&root).unwrap(), plan.selector);
        assert_eq!(fs::read(&wizard).unwrap(), wizard_before);
        assert!(!root.join("installation-journal.json").exists());
    }
}
