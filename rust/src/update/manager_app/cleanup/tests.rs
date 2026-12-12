use super::*;
use std::os::unix::fs::symlink;

#[test]
fn extraction_is_private_unindexed_and_scoped_to_one_archive() {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let archive = base.join("download.tar.gz");
    let input = base.join("after-0");
    write(&input, b"preserve bootstrap").unwrap();
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::fast(),
    ));
    let path = Path::new("inkscape-mcp-launcher").join(APP).join("payload");
    tar.append_path_with_name(&input, &path).unwrap();
    write(&archive, &tar.into_inner().unwrap().finish().unwrap()).unwrap();
    let before = inventory(&base, 5000).unwrap();
    for success in [true, false] {
        let scratch = unpack(&archive, &base).unwrap();
        let dir = scratch.path().to_owned();
        let name = dir.file_name().unwrap().to_str().unwrap();
        assert!(name.starts_with('.') && name.ends_with(".noindex"));
        assert_eq!(fs::metadata(&dir).unwrap().mode() & 0o777, 0o700);
        assert!(dir.join(&path).is_file());
        assert!(!base.join(&path).exists());
        if success {
            scratch.close().unwrap();
        } else {
            drop(scratch); // e.g. signature verification failed
        }
        assert!(absent(&dir));
        assert_eq!(inventory(&base, 5000).unwrap(), before);
    }
    write(&archive, b"broken").unwrap();
    assert!(unpack(&archive, &base).is_err());
    assert_eq!(fs::read_dir(base).unwrap().count(), 2);
}

#[test]
fn replaced_scratch_or_symlink_is_never_cleaned() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let path = root.join(".scratch.noindex");
    let other = root.join("keep");
    let scratch = Scratch::create(&path, None).unwrap();
    fs::rename(&path, &other).unwrap();
    mkdir(&path).unwrap();
    write(&path.join("user"), b"keep").unwrap();
    assert!(scratch.close().is_err());
    assert_eq!(fs::read(path.join("user")).unwrap(), b"keep");
    symlink(&path, root.join("link")).unwrap();
    assert!(Scratch::create(&root.join("link"), Some(&Inventory::new())).is_err());
    assert!(Scratch::create(&path, Some(&Inventory::new())).is_err());
    assert!(other.is_dir());
}

#[cfg(target_os = "macos")]
#[test]
fn preparation_failures_remove_only_recognized_partial_copies() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let stage = root.join("stage.app");
    let files = Inventory::from([
        ("Contents/a".into(), FileIdentity::of(b"a")),
        ("Contents/b".into(), FileIdentity::of(b"b")),
    ]);
    let create = || {
        let stage_guard = Scratch::create(&stage, Some(&files)).unwrap();
        mkdir(&stage.join("Contents")).unwrap();
        write(&stage.join("Contents/a"), b"a").unwrap();
        stage_guard
    };
    drop(create());
    assert!(absent(&stage));
    let guard = create();
    write(&stage.join("Contents/unrecognized"), b"preserve").unwrap();
    drop(guard);
    assert_eq!(fs::read(stage.join("Contents/a")).unwrap(), b"a");
    assert_eq!(
        fs::read(stage.join("Contents/unrecognized")).unwrap(),
        b"preserve"
    );
}

#[test]
fn stage_cleanup_rejects_linked_changed_missing_or_extra_entries_before_mutation() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let other = root.join("outside");
    write(&other, b"b").unwrap();
    for case in [
        "symlink",
        "hardlink",
        "missing",
        "changed",
        "extra-directory",
        "extra",
        "swapped",
    ] {
        let stage = root.join(case);
        mkdir(&stage).unwrap();
        let dir = directory(&stage).unwrap();
        let a = stage.join("a");
        let b = stage.join("b");
        write(&a, b"a").unwrap();
        write(&b, b"b").unwrap();
        let expected = inventory(&stage, 5000).unwrap();
        fs::remove_file(&b).unwrap();
        match case {
            "symlink" => symlink(&other, &b).unwrap(),
            "hardlink" => fs::hard_link(&other, &b).unwrap(),
            "missing" => (),
            "changed" => write(&b, b"c").unwrap(),
            "extra-directory" => {
                write(&b, b"b").unwrap();
                mkdir(&stage.join("foreign")).unwrap();
            }
            "extra" => {
                write(&b, b"b").unwrap();
                write(&stage.join("user"), b"preserve").unwrap();
            }
            _ => {
                fs::rename(&stage, root.join("moved")).unwrap();
                mkdir(&stage).unwrap();
                write(&a, b"a").unwrap();
                write(&b, b"b").unwrap();
            }
        }
        assert!(
            remove_stage(&stage, &dir, &expected, true).is_err(),
            "{case}"
        );
        assert_eq!(fs::read(&a).unwrap(), b"a");
        assert_eq!(fs::read(&other).unwrap(), b"b");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn cancelling_a_review_preserves_other_apps_and_refuses_started_or_stale_plans() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let source = super::super::tests::signed_fixture(&home);
    let applications = home.join("Applications");
    let root = home.join("installation");
    let id = uuid::Uuid::new_v4().to_string();
    let stage = applications.join(format!(".inkscape-mcp-manager-stage-{id}.app"));
    let target = applications.join(APP);
    mkdir(&target).unwrap();
    write(&target.join("installed"), b"preserve").unwrap();
    mkdir(&root).unwrap();
    let _lock = Lock::acquire(&root).unwrap();
    let _app_lock = Lock::manager(&applications).unwrap();
    let after = inventory(&source, 1024 * 1024).unwrap();
    let guard = Scratch::create(&stage, Some(&after)).unwrap();
    copy_verified_app(&source, &stage).unwrap();
    guard.keep();
    let plan = Plan {
        format: 1,
        id: id.clone(),
        source: source.clone(),
        stage: stage.clone(),
        target: target.clone(),
        backup: applications.join(format!(".inkscape-mcp-manager-backup-{id}.app")),
        before: Some(inventory(&target, 1000).unwrap()),
        after,
        online: None,
        retiring: None,
    };
    let prepared = root.join("manager-prepared.json");
    write_json(&prepared, &plan).unwrap();
    let resume = |src: &Path| {
        verify(src)?;
        let cached = json::<Plan>(&prepared)?;
        resume_local(
            &root,
            cached,
            src,
            &target,
            &plan.before,
            &inventory(src, 1024 * 1024)?,
        )
    };
    assert_eq!(resume(&source).unwrap()["preparation_id"], id);
    assert_eq!(resume(&source).unwrap()["manager_stage"], json!(stage));
    assert!(resume(&target).is_err());
    write(&stage.join("unrecognized"), b"preserve").unwrap();
    assert!(resume(&source).is_err());
    assert_eq!(fs::read(stage.join("unrecognized")).unwrap(), b"preserve");
    fs::remove_file(stage.join("unrecognized")).unwrap();
    let cancel =
        |id: &str, kind| cancel_from(&root, &mut json::<Plan>(&prepared)?, &source, id, kind);
    let offline = PreparationKind::Offline;
    assert!(cancel("another-preparation", offline).is_err());
    assert!(cancel(&id, PreparationKind::Online).is_err());
    assert!(
        cancel_from(
            &root,
            &mut json::<Plan>(&prepared).unwrap(),
            &target,
            &id,
            offline
        )
        .is_err()
    );
    for file in [
        plan.backup.clone(),
        root.join("manager-journal.json"),
        root.join("transaction.json"),
    ] {
        symlink(home.join("missing"), &file).unwrap();
        assert!(cancel(&id, offline).is_err());
        assert!(file.is_symlink());
        fs::remove_file(&file).unwrap();
    }
    let recovery = root.join("manager-recovery.json");
    write_json(&recovery, &json!({"state":"recovered","preparation_id":id})).unwrap();
    assert!(cancel(&id, offline).is_err());
    write_json(
        &recovery,
        &json!({"state":"recovered","preparation_id":"old"}),
    )
    .unwrap();
    write(&prepared, b"changed").unwrap();
    assert!(cancel(&id, offline).is_err());
    assert_eq!(inventory(&stage, 1024 * 1024).unwrap(), plan.after);
    write_json(&prepared, &plan).unwrap();
    // Remounting the same DMG can give it a different path. A changed copy
    // must not displace the old review, even when the target is unchanged.
    let remounted = home.join("Remounted.app");
    fs::rename(&source, &remounted).unwrap();
    write(&remounted.join("changed"), b"preserve").unwrap();
    assert!(resume(&remounted).is_err());
    assert!(resume(&stage).is_err());
    require_current_plan(&root, &plan).unwrap();
    fs::remove_file(remounted.join("changed")).unwrap();
    verify(&remounted).unwrap();
    assert_eq!(resume(&remounted).unwrap(), local_review(&plan));
    assert!(require_current_plan(&root, &plan).is_err());
    let mut resumed = json::<Plan>(&prepared).unwrap();
    assert_eq!(resumed.source, remounted);
    assert!(cancel_from(&root, &mut resumed, &source, &id, offline).is_err());
    assert_eq!(
        cancel_from(&root, &mut resumed, &remounted, &id, offline).unwrap(),
        json!({"manager_cancelled":true,"preparation_id":id,"stage_removed":true})
    );
    assert!(absent(&stage) && absent(&prepared));
    assert!(require_current_plan(&root, &plan).is_err());
    assert_eq!(inventory(&remounted, 1024 * 1024).unwrap(), plan.after);
    assert_eq!(inventory(&target, 1000).unwrap(), plan.before.unwrap());
    assert!(recovery.is_file());
    assert!(!installer::manager_recovery_complete(&root));
}

#[test]
fn installed_manager_can_offer_discard_without_looking_up_the_latest_release() {
    let (_temp, root, mut plan) = super::super::tests::coordinated_fixture();
    fs::remove_file(root.join("manager-journal.json")).unwrap();
    plan.id = uuid::Uuid::new_v4().to_string();
    plan.source = plan.target.clone();
    plan.after = plan.online.as_ref().unwrap().manifest.files.clone();
    mark_prepared(&root, &plan).unwrap();
    // The old review cannot be activated after this change. It is still
    // eligible for explicit cancellation, even if the release is no longer listed.
    write(&root.join("settings.json"), b"new settings").unwrap();
    let expected = json!({"preparation_id": plan.id, "tag":"v2.0.0","online":true});
    let before = inventory(&root, 512 * 1024).unwrap();
    assert_eq!(
        discard_review(&root, &plan.source, &plan),
        Some(expected.clone())
    );
    assert!(discard_review(&root, &plan.stage, &plan).is_none());
    assert_eq!(inventory(&root, 512 * 1024).unwrap(), before);
    write_json(
        &root.join("manager-recovery.json"),
        &json!({"state":"recovered","preparation_id":plan.id}),
    )
    .unwrap();
    // Recovery may finish before the coordinator records its final error.
    assert_eq!(
        discard_review(&root, &plan.source, &plan),
        Some(expected.clone())
    );
    let outcome = root.join("manager-outcome.json");
    write_json(
        &outcome,
        &json!({"error":"restart failed","preparation_id":"other"}),
    )
    .unwrap();
    assert!(discard_review(&root, &plan.source, &plan).is_none());
    write_json(
        &outcome,
        &json!({"error":"restart failed","preparation_id":plan.id}),
    )
    .unwrap();
    assert_eq!(
        discard_review(&root, &plan.source, &plan),
        Some(expected.clone())
    );
    mark_prepared(&root, &plan).unwrap();
    assert_eq!(discard_review(&root, &plan.source, &plan), Some(expected));
    write_json(
        &root.join("manager-outcome.json"),
        &prepared_receipt("other", false),
    )
    .unwrap();
    assert!(discard_review(&root, &plan.source, &plan).is_none());
}

#[cfg(target_os = "macos")]
fn abandoned_review(test: impl FnOnce(&Path, &Path, &mut Plan)) {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let apps = home.join("Applications");
    let root = home.join("installation");
    mkdir(&root).unwrap();
    mkdir(&apps).unwrap();
    let _lock = Lock::acquire(&root).unwrap();
    let _apps_lock = Lock::manager(&apps).unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let stage = apps.join(format!(".inkscape-mcp-manager-stage-{id}.app"));
    let source = super::super::tests::signed_fixture(&home);
    copy_verified_app(&source, &stage).unwrap();
    let mut plan = Plan {
        format: 1,
        id: id.clone(),
        source: source.clone(),
        target: apps.join(APP),
        backup: apps.join(format!(".inkscape-mcp-manager-backup-{id}.app")),
        before: None,
        after: inventory(&source, 1024 * 1024).unwrap(),
        stage,
        online: None,
        retiring: None,
    };
    write_json(&root.join("manager-prepared.json"), &plan).unwrap();
    let newer = home.join("Newer.app");
    fs::rename(source, &newer).unwrap();
    write(
        &newer.join("Contents/Resources/instructions/initialize.txt"),
        b"new signed release",
    )
    .unwrap();
    crate::client_management::bounded_output(
        std::process::Command::new("/usr/bin/codesign")
            .args(["--force", "--sign", "-"])
            .arg(&newer),
        8192,
    )
    .unwrap();
    verify(&newer).unwrap();
    test(&root, &newer, &mut plan);
}

#[cfg(target_os = "macos")]
#[test]
fn newer_dmg_and_manually_installed_manager_can_only_discard_the_old_stage() {
    abandoned_review(|root, newer, plan| {
        let id = plan.id.clone();
        let prepared = root.join("manager-prepared.json");
        let current = inventory(newer, 1024 * 1024).unwrap();
        let expected = json!({"online":false,"preparation_id":id});
        assert!(absent(&plan.source));
        assert_ne!(current, plan.after);
        let response = resume_local(
            root,
            json(&prepared).unwrap(),
            newer,
            &plan.target,
            &None,
            &current,
        )
        .unwrap();
        assert_eq!(
            response,
            json!({"manager_ready":false,"pending_manager_update":expected})
        );
        require_current_plan(root, plan).unwrap();
        let target = plan.target.clone();
        copy_verified_app(newer, &target).unwrap();
        assert_eq!(discard_review(root, &target, plan), Some(expected));
        let extra = plan.stage.join("unrecognized");
        write(&extra, b"keep").unwrap();
        assert!(discard_review(root, &target, plan).is_none());
        assert!(cancel_from(root, plan, &target, &id, PreparationKind::Offline).is_err());
        assert_eq!(fs::read(&extra).unwrap(), b"keep");
        require_current_plan(root, plan).unwrap();
        fs::remove_file(extra).unwrap();
        cancel_from(root, plan, &target, &id, PreparationKind::Offline).unwrap();
        assert_eq!(inventory(&target, 1024 * 1024).unwrap(), current);
        assert!(absent(&plan.stage) && absent(&retired(plan)) && absent(&prepared));
    });
}

#[cfg(target_os = "macos")]
#[test]
fn interrupted_cleanup_retries_only_the_recorded_directory_and_known_remaining_bytes() {
    abandoned_review(|root, newer, plan| {
        let id = plan.id.clone();
        let prepared = root.join("manager-prepared.json");
        let original: Plan = json(&prepared).unwrap();
        let path = retired(plan);
        let other = path.with_extension("other");
        mkdir(&path).unwrap();
        assert!(cancel_from(root, plan, newer, &id, PreparationKind::Offline).is_err());
        require_current_plan(root, &original).unwrap();
        fs::remove_dir(&path).unwrap();
        retire_stage(root, plan, &path).unwrap();
        assert_eq!(path.extension().unwrap(), "noindex");
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o700);
        assert!(require_current_plan(root, &original).is_err());
        assert!(absent(&plan.stage));
        fs::remove_file(path.join("Contents/Info.plist")).unwrap();
        let mut resumed: Plan = json(&prepared).unwrap();
        let retry = |plan: &mut Plan| cancel_from(root, plan, newer, &id, PreparationKind::Offline);
        assert!(discard_review(root, newer, &resumed).is_some());
        fs::rename(&path, &other).unwrap();
        copy_tree(&other, &path, 1024 * 1024).unwrap();
        assert!(retry(&mut resumed).is_err());
        fs::rename(&path, path.with_extension("preserved")).unwrap();
        fs::rename(&other, &path).unwrap();
        let extra = path.join("extra");
        write(&extra, b"keep").unwrap();
        let remaining = inventory(&path, 1024 * 1024).unwrap();
        assert!(retry(&mut resumed).is_err());
        assert_eq!(inventory(&path, 1024 * 1024).unwrap(), remaining);
        fs::remove_file(extra).unwrap();
        retry(&mut resumed).unwrap();
        assert!(absent(&path) && absent(&prepared));
        assert!(path.with_extension("preserved").exists());
    });
}

#[cfg(target_os = "macos")]
#[test]
fn cancellation_can_restart_before_the_rename_or_after_the_last_unlink() {
    for before_rename in [true, false] {
        abandoned_review(|root, newer, plan| {
            let prepared = root.join("manager-prepared.json");
            let id = plan.id.clone();
            let path = retired(plan);
            if before_rename {
                plan.retiring = Some(directory_identity(&directory(&plan.stage).unwrap()).unwrap());
                write_json(&prepared, plan).unwrap();
            } else {
                retire_stage(root, plan, &path).unwrap();
                remove_stage(&path, &directory(&path).unwrap(), &plan.after, false).unwrap();
            }
            let mut resumed: Plan = json(&prepared).unwrap();
            assert_eq!(
                discard_review(root, newer, &resumed),
                Some(json!({"online":false,"preparation_id":id}))
            );
            cancel_from(root, &mut resumed, newer, &id, PreparationKind::Offline).unwrap();
            assert!(absent(&plan.stage) && absent(&path) && absent(&prepared));
            assert!(absent(&plan.target));
            verify(newer).unwrap();
        });
    }
}
