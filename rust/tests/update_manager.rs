use inkscape_mcp_rust::update::{
    download::{self, Transport},
    install::*,
    instructions::*,
    manifests::*,
    storage::*,
    transaction::*,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
};
struct Fixture {
    _temp: tempfile::TempDir,
    root: PathBuf,
    settings: Settings,
    before: Selector,
}
fn fixture() -> Fixture {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap().join("installation");
    mkdir(&root).unwrap();
    // Match the two executable entry points in an installed profile. Never run
    // these fixtures. All activation probes go through the staged runtime.
    mkdir(&root.join("bin")).unwrap();
    for name in ["inkscape-mcp", "inkscape-mcp-launcher"] {
        use std::os::unix::fs::PermissionsExt;
        let entry = root.join("bin").join(name);
        write(&entry, b"synthetic launcher").unwrap();
        fs::set_permissions(&entry, fs::Permissions::from_mode(0o700)).unwrap();
    }
    for name in ["runtime", "instructions", "staging", "backups", "history"] {
        mkdir(&root.join(name)).unwrap();
    }
    let binary = Path::new(env!("CARGO_BIN_EXE_inkscape-mcp-rust"));
    let info: Value = serde_json::from_slice(
        &Command::new(binary)
            .arg("--version")
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let build = info["build_id"].as_str().unwrap();
    let runtime = root.join("runtime").join(build);
    mkdir(&runtime.join("bin")).unwrap();
    mkdir(&runtime.join("libexec/inkscape-mcp")).unwrap();
    fs::hard_link(binary, runtime.join("bin/inkscape-mcp")).unwrap();
    for name in [
        "inkscape-mcp-client",
        "inkscape-mcp-supervisor",
        "inkscape-mcp-inx",
        "inkscape-mcp-live",
    ] {
        fs::write(
            runtime.join("bin").join(name),
            "fixture helper; never executed",
        )
        .unwrap();
    }
    write_json(
        &runtime.join("libexec/inkscape-mcp/package.json"),
        &json!({"build_info":info}),
    )
    .unwrap();
    let files = inventory(&runtime, 1024 * 1024 * 1024).unwrap();
    write_json(&runtime.join("FILES.json"), &files).unwrap();
    let instructions = make_bundle(&root, default_files(), "v1");
    let runtime = RuntimeManifest {
        format: 1,
        distribution_tag: "v1".into(),
        build_id: build.into(),
        source_revision: info["revision"].as_str().unwrap().into(),
        os: "macos".into(),
        architecture: "aarch64".into(),
        minimum_os_major: 15,
        text_interface: 1,
        helper_protocol: HELPER_PROTOCOL,
        launcher_minimum: 1,
        asset: Asset {
            name: "runtime.tar.gz".into(),
            identity: FileIdentity::of(b"fixture"),
        },
    };
    let before = Selector {
        format: 1,
        current: Pair {
            runtime,
            instructions,
            tag: "v1".into(),
        },
        previous: None,
        channel: "prerelease".into(),
    };
    let workspace = temp.path().canonicalize().unwrap().join("drawings");
    mkdir(&workspace).unwrap();
    fs::write(workspace.join("original.svg"), "preserve").unwrap();
    let skill = temp
        .path()
        .canonicalize()
        .unwrap()
        .join("skills/inkscape-mcp");
    mkdir(&skill.join("agents")).unwrap();
    mkdir(&skill.join(".inkscape-mcp-upstream/agents")).unwrap();
    for name in ["SKILL.md", "agents/openai.yaml"] {
        let bytes = read(
            &instruction_path(&root, &before.current)
                .unwrap()
                .join("skills/inkscape-mcp")
                .join(name),
            256 * 1024,
        )
        .unwrap();
        write(&skill.join(name), &bytes).unwrap();
        write(&skill.join(".inkscape-mcp-upstream").join(name), &bytes).unwrap();
    }
    write(
        &skill.join(".inkscape-mcp-owner"),
        root.to_str().unwrap().as_bytes(),
    )
    .unwrap();
    let settings = Settings {
        legacy_skill_owner: root.clone(),
        format: 1,
        environment: BTreeMap::from([
            (
                "INKSCAPE_MCP_WORKSPACE_ROOTS".into(),
                workspace.display().to_string(),
            ),
            ("PATH".into(), "/usr/bin:/bin".into()),
            ("INKSCAPE_MCP_LIVE_ENABLED".into(), "false".into()),
            ("INKSCAPE_MCP_ENGINE_MODE".into(), "per_call".into()),
        ]),
        skills: vec![skill],
    };
    write_json(&root.join("active.json"), &before).unwrap();
    write_json(&root.join("settings.json"), &settings).unwrap();
    Fixture {
        _temp: temp,
        root,
        settings,
        before,
    }
}
fn make_bundle(
    root: &Path,
    files: BTreeMap<String, Vec<u8>>,
    version: &str,
) -> InstructionManifest {
    let m = manifest(version, &files);
    let target = root.join("instructions").join(&m.content_id);
    mkdir(&target).unwrap();
    for (name, bytes) in files {
        let p = target.join(name);
        mkdir(p.parent().unwrap()).unwrap();
        write(&p, &bytes).unwrap();
    }
    write_json(&target.join("manifest.json"), &m).unwrap();
    m
}
fn next(f: &Fixture) -> Selector {
    let mut files = default_files();
    files
        .get_mut("initialize.txt")
        .unwrap()
        .extend_from_slice(b"\nExternal update test.");
    files
        .get_mut("skills/inkscape-mcp/SKILL.md")
        .unwrap()
        .extend_from_slice(b"\nUpstream update.");
    let mut next = f.before.clone();
    next.current.instructions = make_bundle(&f.root, files, "v2");
    next.current.tag = "v2".into();
    next.previous = Some(f.before.current.clone());
    next
}

fn history_path(root: &Path, selected: &Selector) -> PathBuf {
    let key = FileIdentity::of(&serde_json::to_vec(&selected.current).unwrap()).sha256;
    root.join("history").join(format!("{key}.json"))
}

fn legacy_history(root: &Path, before: &Selector, after: &Selector) -> PathBuf {
    let path = history_path(root, after);
    let record = Journal {
        format: FORMAT,
        id: uuid::Uuid::new_v4().to_string(),
        before: before.clone(),
        after: after.clone(),
        skills: vec![],
    };
    write_json(&path, &record).unwrap();
    path
}

fn runtime_selection(previous: &Selector, tag: &str) -> Selector {
    let mut next = previous.clone();
    next.previous = Some(previous.current.clone());
    next.current.runtime.distribution_tag = tag.into();
    next.current.tag = tag.into();
    next
}

#[test]
fn damaged_optional_origins_do_not_block_retained_text_or_verified_rollback() {
    let f = fixture();
    let old = runtime_selection(&f.before, "v0.1.10");
    let active = runtime_selection(&old, "v0.1.9");
    write_json(&f.root.join("active.json"), &old).unwrap();
    let malformed = legacy_history(&f.root, &f.before, &old);
    write(&malformed, b"broken history").unwrap();
    activate(&f.root, old.clone(), active.clone(), &f.settings, None).unwrap();
    assert_eq!(selector(&f.root).unwrap(), active);
    let origins = |selection: &Selector| {
        let record: Journal = json(&history_path(&f.root, selection)).unwrap();
        f.root
            .join("backups")
            .join(record.id)
            .join("instruction-releases.json")
    };
    let assert_unknown = |selection: &Selector| {
        let record: Value = json(&origins(selection)).unwrap();
        assert_eq!(record["before"], Value::Null);
        assert_eq!(record["after"], Value::Null);
    };
    assert_unknown(&active);
    write(&origins(&active), b"unreadable").unwrap();
    let later = runtime_selection(&active, "v0.1.13");
    activate(&f.root, active.clone(), later.clone(), &f.settings, None).unwrap();
    assert_unknown(&later);
    write(&origins(&later), b"unreadable").unwrap();
    assert!(rollback(&f.root, &f.settings).unwrap().changed);
    let reverted = selector(&f.root).unwrap();
    assert_eq!(reverted.current, active.current);
    assert_unknown(&reverted);
    // The journal itself is still mandatory for rollback.
    let path = history_path(&f.root, &reverted);
    let mut corrupted: Journal = json(&path).unwrap();
    corrupted.id = "..".into();
    write_json(&path, &corrupted).unwrap();
    assert!(rollback(&f.root, &f.settings).is_err());
    assert_eq!(selector(&f.root).unwrap(), reverted);
}

fn stage_interrupted_update(f: &Fixture) -> Journal {
    let id = "crash-fixture";
    let base = f.root.join("backups").join(id);
    mkdir(&base).unwrap();
    let skills = f
        .settings
        .skills
        .iter()
        .enumerate()
        .map(|(i, skill)| {
            let staged = base.join(format!("new-{i}"));
            let before = inventory(skill, 16 * 1024 * 1024).unwrap();
            copy_tree(skill, &staged, 16 * 1024 * 1024).unwrap();
            write(&staged.join("SKILL.md"), b"candidate").unwrap();
            SkillChange {
                destination: skill.clone(),
                before,
                after: inventory(&staged, 16 * 1024 * 1024).unwrap(),
            }
        })
        .collect();
    let journal = Journal {
        format: 1,
        id: id.into(),
        before: f.before.clone(),
        after: next(f),
        skills,
    };
    write_json(&base.join("selector-before.json"), &journal.before).unwrap();
    write_json(&f.root.join("transaction.json"), &journal).unwrap();
    journal
}

fn publish_interrupted_update(root: &Path, journal: &Journal, phase: usize) {
    let base = root.join("backups").join(&journal.id);
    for (i, skill) in journal.skills.iter().enumerate() {
        if phase >= 1 {
            fs::rename(&skill.destination, base.join(format!("old-{i}"))).unwrap();
        }
        if phase >= 2 {
            fs::rename(base.join(format!("new-{i}")), &skill.destination).unwrap();
        }
    }
    if phase >= 3 {
        write_json(&root.join("active.json"), &journal.after).unwrap();
    }
    for (i, skill) in journal.skills.iter().enumerate() {
        if phase >= 4 {
            fs::rename(&skill.destination, base.join(format!("interrupted-{i}"))).unwrap();
        }
        if phase >= 5 {
            fs::rename(base.join(format!("old-{i}")), &skill.destination).unwrap();
        }
    }
    if phase >= 6 {
        fs::rename(base.join("selector-before.json"), root.join("active.json")).unwrap();
    }
}
#[test]
fn real_stdio_text_update_preserves_custom_skill_and_rollback_refuses_later_edits() {
    let f = fixture();
    let skill = &f.settings.skills[0];
    let before = read(&skill.join("SKILL.md"), 256 * 1024).unwrap();
    let mut custom = b"Local customization.\n".to_vec();
    custom.extend_from_slice(&before);
    write(&skill.join("SKILL.md"), &custom).unwrap();
    let after = next(&f);
    assert!(
        activate(&f.root, f.before.clone(), after.clone(), &f.settings, None)
            .unwrap()
            .changed
    );
    assert_eq!(selector(&f.root).unwrap(), after);
    let updated = String::from_utf8(read(&skill.join("SKILL.md"), 256 * 1024).unwrap()).unwrap();
    assert!(updated.contains("Local customization."));
    assert!(updated.contains("Upstream update."));
    write(&skill.join("extra.txt"), b"later user edit").unwrap();
    assert!(rollback(&f.root, &f.settings).is_err());
    fs::remove_file(skill.join("extra.txt")).unwrap();
    assert!(rollback(&f.root, &f.settings).unwrap().changed);
    assert_eq!(selector(&f.root).unwrap().current, f.before.current);
    assert_eq!(read(&skill.join("SKILL.md"), 256 * 1024).unwrap(), custom);
    assert_eq!(
        fs::read_to_string(
            Path::new(&f.settings.environment["INKSCAPE_MCP_WORKSPACE_ROOTS"]).join("original.svg")
        )
        .unwrap(),
        "preserve"
    );
}
#[test]
fn skill_conflict_and_noop_preserve_active_state() {
    let f = fixture();
    let before = inventory(&f.settings.skills[0], 16 * 1024 * 1024).unwrap();
    assert!(
        !activate(
            &f.root,
            f.before.clone(),
            f.before.clone(),
            &f.settings,
            None
        )
        .unwrap()
        .changed
    );
    let mut files = default_files();
    files.insert(
        "skills/inkscape-mcp/SKILL.md".into(),
        b"Upstream rewrote everything\n".to_vec(),
    );
    let mut after = f.before.clone();
    after.current.instructions = make_bundle(&f.root, files, "v2");
    write(
        &f.settings.skills[0].join("SKILL.md"),
        b"User rewrote everything\n",
    )
    .unwrap();
    let edited = inventory(&f.settings.skills[0], 16 * 1024 * 1024).unwrap();
    assert_ne!(before, edited);
    assert!(
        activate(&f.root, f.before.clone(), after, &f.settings, None)
            .unwrap_err()
            .contains("conflict")
    );
    assert_eq!(selector(&f.root).unwrap(), f.before);
    assert_eq!(
        inventory(&f.settings.skills[0], 16 * 1024 * 1024).unwrap(),
        edited
    );
    assert!(!f.root.join("transaction.json").exists());
}
#[test]
fn crash_recovery_at_each_move_boundary_is_idempotent_and_locked() {
    use std::{
        io::Read,
        os::unix::process::ExitStatusExt,
        process::Stdio,
        time::{Duration, Instant},
    };
    const CHILD_ROOT: &str = "INKSCAPE_TEST_INTERRUPTED_UPDATE_ROOT";
    const CHILD_PHASE: &str = "INKSCAPE_TEST_INTERRUPTED_UPDATE_PHASE";
    if let Some(root) = std::env::var_os(CHILD_ROOT) {
        let root = PathBuf::from(root);
        let phase = std::env::var(CHILD_PHASE).unwrap().parse().unwrap();
        let _lock = Lock::acquire(&root).unwrap();
        let journal: Journal = json(&root.join("transaction.json")).unwrap();
        publish_interrupted_update(&root, &journal, phase);
        write(&root.join("fixture-ready"), b"ready").unwrap();
        // EOF also releases the child if the parent unwinds before killing it.
        let _ = std::io::stdin().read(&mut [0]);
        return;
    }
    for phase in 0..7 {
        let f = fixture();
        let journal = stage_interrupted_update(&f);
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "crash_recovery_at_each_move_boundary_is_idempotent_and_locked",
            ])
            .env(CHILD_ROOT, &f.root)
            .env(CHILD_PHASE, phase.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !f.root.join("fixture-ready").is_file() {
            assert!(child.try_wait().unwrap().is_none(), "fixture exited");
            assert!(Instant::now() < deadline, "fixture readiness timed out");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(Lock::acquire(&f.root).is_err());
        assert!(inkscape_mcp_rust::update::installer::recover(&f.root).is_err());
        child.kill().unwrap();
        assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGKILL));
        // Discovery also inspects client registrations. Isolate them without
        // changing the environment of parallel tests.
        let home = f.root.parent().unwrap().join("home");
        mkdir(&home.join(".codex")).unwrap();
        let inspection = Command::new(env!("CARGO_BIN_EXE_inkscape-mcp-launcher"))
            .args(["install-inspect", "--json", "--install-dir"])
            .arg(&f.root)
            .env("HOME", &home)
            .env("CODEX_HOME", home.join(".codex"))
            .output()
            .unwrap();
        assert!(inspection.status.success());
        let inspected: Value = serde_json::from_slice(&inspection.stdout).unwrap();
        assert_eq!(inspected["recovery_required"], true);
        assert_eq!(
            inkscape_mcp_rust::update::installer::recover(&f.root).unwrap()["changed"],
            true,
            "phase {phase}"
        );
        assert!(!recover(&f.root, &f.settings).unwrap());
        assert_eq!(selector(&f.root).unwrap(), f.before);
        let skill = &journal.skills[0];
        assert_eq!(
            inventory(&skill.destination, 16 * 1024 * 1024).unwrap(),
            skill.before
        );
        if phase == 3 {
            inkscape_mcp_rust::client_management::probe(
                Command::new(env!("CARGO_BIN_EXE_inkscape-mcp-launcher"))
                    .arg("--install-dir")
                    .arg(&f.root),
                Duration::from_secs(30),
            )
            .unwrap();
        }
    }
}

#[test]
fn invalid_recovery_inputs_leave_both_skills_and_selector_in_place() {
    for (name, expected_error) in [
        ("selector-before.json", "recovery selector backup differs"),
        ("old-0", "missing recovery skill backup"),
        ("old-0/SKILL.md", "transaction backup changed"),
        ("interrupted-0", "transaction destination occupied"),
    ] {
        let mut f = fixture();
        let first = &f.settings.skills[0];
        let second = first.with_file_name("second-skill");
        copy_tree(first, &second, 16 * 1024 * 1024).unwrap();
        f.settings.skills.push(second);
        let journal = stage_interrupted_update(&f);
        publish_interrupted_update(&f.root, &journal, 3);
        let base = f.root.join("backups").join(&journal.id);
        match name {
            "selector-before.json" => write_json(&base.join(name), &journal.after).unwrap(),
            "old-0" => fs::rename(base.join(name), base.join("retained-old-0")).unwrap(),
            "old-0/SKILL.md" => write(&base.join(name), b"altered backup").unwrap(),
            _ => write(&base.join(name), b"preserve existing evidence").unwrap(),
        }
        let error = recover(&f.root, &f.settings).unwrap_err();
        assert!(error.contains(expected_error), "{error}");
        assert_eq!(selector(&f.root).unwrap(), journal.after);
        for skill in &journal.skills {
            assert_eq!(
                inventory(&skill.destination, 16 * 1024 * 1024).unwrap(),
                skill.after,
                "recovery modified {} with {name} invalid",
                skill.destination.display()
            );
        }
        assert!(f.root.join("transaction.json").is_file());
        assert!(!base.join("interrupted-1").exists());
    }
}
struct Fake(BTreeMap<String, Vec<u8>>);
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn release_fixture(f: &Fixture, tag: &str) -> ReleaseManifest {
    ReleaseManifest {
        format: 1,
        tag: tag.into(),
        prerelease: true,
        runtime: f.before.current.runtime.clone(),
        instructions: f.before.current.instructions.clone(),
        instruction_asset: Asset {
            name: "text.tar.gz".into(),
            identity: FileIdentity::of(b"fixture"),
        },
        launcher_asset: Asset {
            name: "launcher.tar.gz".into(),
            identity: FileIdentity::of(b"fixture"),
        },
    }
}
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn releases_fixture(releases: &[ReleaseManifest]) -> Fake {
    let mut fake = Fake(BTreeMap::new());
    fake.0.insert("https://api.github.com/repos/P1oN/inkscape-mcp-server/releases?per_page=100&page=1".into(),serde_json::to_vec(&releases.iter().map(|r|json!({"tag_name":r.tag,"draft":false,"prerelease":r.prerelease,"assets":[{"name":download::MANIFEST_ASSET}]})).collect::<Vec<_>>()).unwrap());
    for release in releases {
        fake.0.insert(
            download::asset_url(&release.tag, download::MANIFEST_ASSET).unwrap(),
            serde_json::to_vec(release).unwrap(),
        );
    }
    fake
}
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn same_release_completes_either_partial_order_and_review_binds_all_manifest_bytes() {
    use inkscape_mcp_rust::update::manager::{self, Component};
    let f = fixture();
    let mut release = release_fixture(&f, "v2.0.0");
    release.runtime.build_id = "new-runtime".into();
    let mut files = default_files();
    files
        .get_mut("initialize.txt")
        .unwrap()
        .extend_from_slice(b"\nnew instructions\n");
    release.instructions = manifest("new-text", &files);
    for component in [Component::Instructions, Component::Runtime] {
        let mut partial = f.before.clone();
        partial.current.tag = release.tag.clone();
        match component {
            Component::Runtime => partial.current.instructions = release.instructions.clone(),
            _ => partial.current.runtime = release.runtime.clone(),
        };
        write_json(&f.root.join("active.json"), &partial).unwrap();
        let check = manager::update(
            &f.root,
            &releases_fixture(&[release.clone()]),
            component,
            true,
            Some("prerelease"),
            None,
            27,
        )
        .unwrap();
        assert_eq!(
            check["update_available"], true,
            "remaining component hidden by selected tag"
        );
    }
    write_json(&f.root.join("active.json"), &f.before).unwrap();
    let checked = manager::update(
        &f.root,
        &releases_fixture(&[release.clone()]),
        Component::Both,
        true,
        Some("prerelease"),
        None,
        27,
    )
    .unwrap();
    for asset in [false, true] {
        let mut replaced = release.clone();
        if asset {
            replaced.runtime.asset.identity = FileIdentity::of(b"replacement runtime archive");
        } else {
            files
                .get_mut("initialize.txt")
                .unwrap()
                .extend_from_slice(b"changed under same text version");
            replaced.instructions = manifest("new-text", &files);
        }
        let result = manager::update_reviewed(
            &f.root,
            &releases_fixture(&[replaced]),
            Component::Both,
            false,
            Some("prerelease"),
            Some(&release.tag),
            27,
            checked["review_id"].as_str(),
        );
        assert!(result.unwrap_err().contains("reviewed update changed"));
        assert_eq!(selector(&f.root).unwrap(), f.before);
    }
}
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn mixed_components_keep_the_newer_one_and_offer_the_other_on_stable() {
    use inkscape_mcp_rust::update::manager::{self, Component};
    struct StopAtDownload<'a>(&'a Fake);
    impl Transport for StopAtDownload<'_> {
        fn get(&self, url: &str, limit: u64) -> Result<Vec<u8>> {
            if url.ends_with(".tar.gz") {
                return Err(format!("requested {url}"));
            }
            self.0.get(url, limit)
        }
    }
    let f = fixture();
    let mut stable = release_fixture(&f, "v1.1.0");
    stable.prerelease = false;
    stable.runtime.distribution_tag = stable.tag.clone();
    stable.runtime.build_id = "stable-runtime".into();
    let mut files = default_files();
    files
        .get_mut("initialize.txt")
        .unwrap()
        .extend_from_slice(b"\nStable text\n");
    stable.instructions = manifest(&"a".repeat(40), &files);
    let network = releases_fixture(std::slice::from_ref(&stable));
    // Older signed installations carry no sortable release. Startup discovery
    // must not offer an implicit replacement of either unknown component.
    let mut legacy = f.before.clone();
    legacy.current.tag = "bundled".into();
    legacy.current.runtime.distribution_tag = "bundled".into();
    legacy.current.instructions.version = "b".repeat(40);
    write_json(&f.root.join("active.json"), &legacy).unwrap();
    let checked = manager::check_bundled(&f.root, &network, &f.root, "stable", 27).unwrap();
    assert_eq!(checked["update_available"], false);
    for name in ["runtime", "instructions"] {
        assert_eq!(checked["plan"][name]["changes"], false);
        assert!(
            checked["plan"][name]["reason"]
                .as_str()
                .unwrap()
                .contains("--release")
        );
    }
    let explicit = manager::update(
        &f.root,
        &network,
        Component::Both,
        true,
        Some("stable"),
        Some(&stable.tag),
        27,
    )
    .unwrap();
    assert_eq!(explicit["plan"]["runtime"]["changes"], true);
    assert_eq!(explicit["plan"]["instructions"]["changes"], true);
    assert_eq!(selector(&f.root).unwrap(), legacy);
    let mut old = f.before.current.clone();
    old.tag = "v1.0.0".into();
    old.runtime.distribution_tag = old.tag.clone();
    old.instructions.version = "b".repeat(40);
    for (ahead, behind, selected, skipped, origin) in [
        (
            Component::Instructions,
            Component::Runtime,
            "runtime",
            "instructions",
            "v1.2.0-beta.1",
        ),
        (
            Component::Runtime,
            Component::Instructions,
            "instructions",
            "runtime",
            "v1.2.0-beta.1",
        ),
        (
            Component::Instructions,
            Component::Runtime,
            "runtime",
            "instructions",
            "local-candidate",
        ),
        (
            Component::Runtime,
            Component::Instructions,
            "instructions",
            "runtime",
            "local-candidate",
        ),
    ] {
        let mut partial = f.before.clone();
        partial.previous = Some(old.clone());
        partial.current = old.clone();
        partial.current.tag = origin.into();
        match ahead {
            Component::Runtime => {
                partial.current.runtime.distribution_tag = partial.current.tag.clone();
                partial.current.runtime.build_id = "preview-runtime".into();
            }
            _ => {
                files
                    .get_mut("initialize.txt")
                    .unwrap()
                    .extend_from_slice(b"\nPreview text\n");
                partial.current.instructions = manifest(&"c".repeat(40), &files);
            }
        }
        write_json(&f.root.join("active.json"), &partial).unwrap();
        let first = Selector {
            current: old.clone(),
            ..f.before.clone()
        };
        let record = legacy_history(&f.root, &first, &partial);
        let recorded = fs::read(&record).unwrap();
        let check = |component, release| {
            manager::update(
                &f.root,
                &network,
                component,
                true,
                Some("stable"),
                release,
                27,
            )
            .unwrap()
        };
        for component in [behind, Component::Both] {
            let checked = check(component, None);
            assert_eq!(checked["update_available"], true);
            assert_eq!(checked["plan"][selected]["changes"], true);
            assert_eq!(checked["plan"][skipped]["changes"], false);
            assert_eq!(
                checked["plan"][skipped]["to"],
                checked["plan"][skipped]["from"]
            );
        }
        let blocked = check(ahead, None);
        assert_eq!(blocked["update_available"], false);
        let explicit = check(ahead, Some("v1.1.0"));
        assert_eq!(explicit["update_available"], true);
        assert!(explicit["plan"][skipped].get("manual_update").is_none());
        if origin == "local-candidate" {
            assert_eq!(blocked["plan"][skipped]["manual_update"], true);
        } else {
            assert!(blocked["plan"][skipped].get("manual_update").is_none());
            assert!(
                blocked["plan"][skipped]["reason"]
                    .as_str()
                    .unwrap()
                    .contains("newer")
            );
            assert!(
                explicit["plan"][skipped]["reason"]
                    .as_str()
                    .unwrap()
                    .contains("downgrade")
            );
        }
        assert_eq!(selector(&f.root).unwrap(), partial);
        let apply = |component, channel: &str, checked: &Value| {
            manager::update_reviewed(
                &f.root,
                &StopAtDownload(&network),
                component,
                false,
                Some(channel),
                Some(&stable.tag),
                27,
                checked["review_id"].as_str(),
            )
            .unwrap_err()
        };
        let asset = |component| match component {
            Component::Instructions => "text.tar.gz",
            _ => "runtime.tar.gz",
        };
        let automatic = check(Component::Both, None);
        let reviewed = manager::update_reviewed(
            &f.root,
            &network,
            Component::Both,
            true,
            Some("stable"),
            Some(&stable.tag),
            27,
            automatic["review_id"].as_str(),
        )
        .unwrap();
        assert_eq!(reviewed["plan"], automatic["plan"]);
        assert_eq!(reviewed["review_id"], automatic["review_id"]);
        assert!(reviewed["plan"][selected].get("manual_update").is_none());
        if origin == "local-candidate" {
            assert_eq!(reviewed["plan"][skipped]["manual_update"], true);
        }
        assert!(apply(Component::Both, "stable", &automatic).ends_with(asset(behind)));
        assert!(apply(ahead, "stable", &explicit).ends_with(asset(ahead)));
        // Even when both channels offer the same release and only one component
        // would change, changing the review scope must stop before downloading.
        for (component, channel) in [
            (ahead, "stable"),
            (behind, "stable"),
            (Component::Both, "prerelease"),
        ] {
            assert!(apply(component, channel, &automatic).contains("reviewed update changed"));
        }
        assert_eq!(selector(&f.root).unwrap(), partial);
        // The Manager pins a reviewed automatic offer. Its --release must
        // not turn a skipped component into an explicit downgrade.
        let pinned = manager::update_reviewed(
            &f.root,
            &network,
            ahead,
            false,
            Some("stable"),
            Some(&stable.tag),
            27,
            blocked["review_id"].as_str(),
        )
        .unwrap();
        assert_eq!(pinned["changed"], false);
        assert_eq!(pinned["plan"], blocked["plan"]);
        partial.channel = "stable".into();
        assert_eq!(selector(&f.root).unwrap(), partial);
        assert_eq!(fs::read(&record).unwrap(), recorded);
        fs::remove_file(record).unwrap();
        assert_eq!(fs::read_dir(f.root.join("history")).unwrap().count(), 0);
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn missing_legacy_history_or_damaged_origin_requires_explicit_text_replacement() {
    use inkscape_mcp_rust::update::manager::{self, Component};
    let f = fixture();
    let mut original = f.before.clone();
    original.current.tag = "v0.1.12".into();
    original.current.instructions.version = "a".repeat(40);
    let first = runtime_selection(&original, "v0.1.10");
    let second = runtime_selection(&first, "v0.1.9");
    let earlier = legacy_history(&f.root, &original, &first);
    let active = legacy_history(&f.root, &first, &second);
    write_json(&f.root.join("active.json"), &second).unwrap();
    let mut release = release_fixture(&f, "v0.1.11");
    release.runtime.distribution_tag = release.tag.clone();
    release.runtime.build_id = "eleven".into();
    release.instructions = next(&f).current.instructions;
    let network = releases_fixture(std::slice::from_ref(&release));
    let check = |component, pin| {
        manager::update(&f.root, &network, component, true, None, pin, 27).unwrap()
    };
    let known = check(Component::Both, None);
    assert_eq!(known["plan"]["instructions"]["changes"], false);
    assert!(
        known["plan"]["instructions"]["reason"]
            .as_str()
            .unwrap()
            .contains("newer")
    );
    let unknown = || {
        let automatic = check(Component::Both, None);
        assert_eq!(automatic["plan"]["instructions"]["changes"], false);
        assert!(
            automatic["plan"]["instructions"]["reason"]
                .as_str()
                .unwrap()
                .contains("--release")
        );
        assert_eq!(automatic["plan"]["runtime"]["changes"], true);
        let pinned = manager::update_reviewed(
            &f.root,
            &network,
            Component::Both,
            true,
            None,
            Some(&release.tag),
            27,
            automatic["review_id"].as_str(),
        )
        .unwrap();
        assert_eq!(pinned["plan"], automatic["plan"]);
        assert_eq!(
            check(Component::Instructions, Some(&release.tag))["update_available"],
            true
        );
        assert_eq!(selector(&f.root).unwrap(), second);
    };
    fs::remove_file(earlier).unwrap();
    unknown();
    // A restored record for the same pair can belong to a different chain.
    let mut unrelated = original.clone();
    unrelated.current.tag = "v0.1.8".into();
    let other_first = runtime_selection(&unrelated, "v0.1.10");
    assert_eq!(other_first.current, first.current);
    legacy_history(&f.root, &unrelated, &other_first);
    unknown();
    legacy_history(&f.root, &original, &first);
    let record: Journal = json(&active).unwrap();
    let backup = f.root.join("backups").join(&record.id);
    mkdir(&backup).unwrap();
    write(&backup.join("instruction-releases.json"), b"broken sidecar").unwrap();
    unknown();
    write(&active, b"broken history").unwrap();
    unknown();
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn review_binds_both_executables_and_rejects_a_damaged_bootstrap() {
    use inkscape_mcp_rust::update::manager::{self, Component};
    let f = fixture();
    let release = release_fixture(&f, "v2.0.0");
    let network = releases_fixture(std::slice::from_ref(&release));
    let review = manager::update(&f.root, &network, Component::Both, true, None, None, 27).unwrap();
    let apply = |token| {
        manager::update_reviewed(
            &f.root,
            &network,
            Component::Both,
            false,
            None,
            Some(&release.tag),
            27,
            token,
        )
    };
    for name in ["bin/inkscape-mcp", "bin/inkscape-mcp-launcher"] {
        let entry = f.root.join(name);
        let receipt = f.root.join("bootstrap.json");
        fs::write(&entry, b"modified executable").unwrap();
        assert!(
            apply(review["review_id"].as_str())
                .unwrap_err()
                .contains("reviewed update changed")
        );
        write_json(&receipt, &bootstrap_identity(b"synthetic launcher")).unwrap();
        assert!(
            apply(None)
                .unwrap_err()
                .contains("Repair the installed launcher")
        );
        assert_eq!(selector(&f.root).unwrap(), f.before);
        fs::write(entry, b"synthetic launcher").unwrap();
        assert_eq!(apply(None).unwrap()["changed"], false);
        fs::remove_file(receipt).unwrap();
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn update_releases_the_lock_for_every_request_and_rejects_changed_inputs() {
    use inkscape_mcp_rust::update::manager::{self, Component};
    use std::os::unix::fs::PermissionsExt;
    struct Racing<'a> {
        installation: &'a Fixture,
        network: Fake,
        mutation: &'a str,
    }
    impl Transport for Racing<'_> {
        fn get(&self, url: &str, limit: u64) -> Result<Vec<u8>> {
            let f = self.installation;
            let _lock = Lock::acquire(&f.root).expect("network call blocked offline reconnect");
            if url.ends_with("runtime.tar.gz") {
                match self.mutation {
                    name @ ("bin/inkscape-mcp" | "bin/inkscape-mcp-launcher") => {
                        fs::write(f.root.join(name), b"changed but executable").unwrap();
                    }
                    "permissions" => fs::set_permissions(
                        f.root.join("bin/inkscape-mcp"),
                        fs::Permissions::from_mode(0o600),
                    )
                    .unwrap(),
                    "settings" => {
                        let mut settings = f.settings.clone();
                        settings
                            .environment
                            .insert("INKSCAPE_MCP_LIVE_ENABLED".into(), "true".into());
                        write_json(&f.root.join("settings.json"), &settings)?;
                    }
                    "selector" => {
                        let mut selected = f.before.clone();
                        selected.channel = "stable".into();
                        write_json(&f.root.join("active.json"), &selected)?;
                    }
                    journal => write(&f.root.join(journal), b"pending")?,
                }
            }
            self.network.get(url, limit)
        }
    }
    let f = fixture();
    for mutation in [
        "permissions",
        "bin/inkscape-mcp",
        "bin/inkscape-mcp-launcher",
        "settings",
        "selector",
        "transaction.json",
        "installation-journal.json",
        "manager-journal.json",
        "bootstrap.json",
        "manager-last.json",
    ] {
        let mut next = release_fixture(&f, "v2.0.0");
        next.runtime.build_id = "runtime-two".into();
        next.runtime.distribution_tag = next.tag.clone();
        let mut network = releases_fixture(std::slice::from_ref(&next));
        network.0.insert(
            download::asset_url(&next.tag, &next.runtime.asset.name).unwrap(),
            b"fixture".to_vec(),
        );
        let racing = Racing {
            installation: &f,
            network,
            mutation,
        };
        let failure = manager::update(&f.root, &racing, Component::Runtime, false, None, None, 27)
            .unwrap_err();
        assert!(
            failure.contains("installation changed"),
            "{mutation}: {failure}"
        );
        assert_eq!(selector(&f.root).unwrap().current, f.before.current);
        assert_eq!(fs::read_dir(f.root.join("staging")).unwrap().count(), 0);
        assert_eq!(fs::read_dir(f.root.join("history")).unwrap().count(), 0);
        match mutation {
            name @ ("bin/inkscape-mcp" | "bin/inkscape-mcp-launcher") => {
                fs::write(f.root.join(name), b"synthetic launcher").unwrap();
            }
            "permissions" => fs::set_permissions(
                f.root.join("bin/inkscape-mcp"),
                fs::Permissions::from_mode(0o700),
            )
            .unwrap(),
            "settings" => write_json(&f.root.join("settings.json"), &f.settings).unwrap(),
            "selector" => write_json(&f.root.join("active.json"), &f.before).unwrap(),
            name => fs::remove_file(f.root.join(name)).unwrap(),
        }
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn discovery_skips_incompatible_releases_but_refuses_corrupt_manifests() {
    let f = fixture();
    let release = release_fixture(&f, "v2.0.0");
    let latest = release_fixture(&f, "v2.1.0");
    let unsorted = releases_fixture(&[release.clone(), latest.clone()]);
    assert_eq!(
        download::discover_compatible(&unsorted, "prerelease", None, 27).unwrap(),
        latest
    );
    let mut incompatible = release.clone();
    incompatible.tag = "v3.0.0".into();
    incompatible.runtime.launcher_minimum = LAUNCHER_VERSION + 1;
    let fake = releases_fixture(&[incompatible.clone(), release.clone()]);
    assert_eq!(
        download::discover_compatible(&fake, "prerelease", None, 27)
            .unwrap()
            .tag,
        release.tag
    );
    assert!(
        download::discover_compatible(&fake, "prerelease", Some(&incompatible.tag), 27)
            .unwrap_err()
            .contains("launcher upgrade")
    );
    incompatible.runtime.asset.identity.sha256 = "invalid".into();
    assert!(
        download::discover_compatible(
            &releases_fixture(&[incompatible, release]),
            "prerelease",
            None,
            27
        )
        .is_err()
    );
}
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn startup_checks_prepared_but_uninstalled_components_and_never_mutates() {
    use inkscape_mcp_rust::update::manager;
    let f = fixture();
    fs::remove_file(f.root.join("settings.json")).unwrap();
    fs::remove_file(f.root.join("active.json")).unwrap();
    let bundle = f.root.parent().unwrap().join("ManagerResources");
    mkdir(&bundle).unwrap();
    copy_tree(
        &instruction_path(&f.root, &f.before.current).unwrap(),
        &bundle.join("instructions"),
        2 * 1024 * 1024,
    )
    .unwrap();
    write_json(
        &bundle.join("offline-components.json"),
        &json!({"runtime_build":f.before.current.runtime.build_id,"distribution":"v1.0.0"}),
    )
    .unwrap();
    let release = ReleaseManifest {
        format: 1,
        tag: "v2.0.0".into(),
        prerelease: true,
        runtime: f.before.current.runtime.clone(),
        instructions: f.before.current.instructions.clone(),
        instruction_asset: Asset {
            name: "text.tar.gz".into(),
            identity: FileIdentity::of(b"fixture"),
        },
        launcher_asset: Asset {
            name: "launcher.tar.gz".into(),
            identity: FileIdentity::of(b"fixture"),
        },
    };
    let fake_for = |release: &ReleaseManifest| {
        Fake(BTreeMap::from([
        ("https://api.github.com/repos/P1oN/inkscape-mcp-server/releases?per_page=100&page=1".into(),serde_json::to_vec(&json!([{"tag_name":release.tag,"draft":false,"prerelease":release.prerelease,"assets":[{"name":download::MANIFEST_ASSET}]}])).unwrap()),
        (download::asset_url(&release.tag,download::MANIFEST_ASSET).unwrap(),serde_json::to_vec(release).unwrap())]))
    };
    let before = inventory(&f.root, 1024 * 1024 * 1024).unwrap();
    assert_eq!(
        manager::check_bundled(&f.root, &fake_for(&release), &bundle, "prerelease", 27).unwrap()["update_available"],
        false
    );
    let mut changed = release.clone();
    changed.runtime.build_id = "new-runtime".into();
    changed.runtime.distribution_tag = changed.tag.clone();
    let result =
        manager::check_bundled(&f.root, &fake_for(&changed), &bundle, "prerelease", 27).unwrap();
    assert_eq!(result["update_available"], true);
    assert_eq!(result["baseline"], "bundled");
    write_json(
        &bundle.join("offline-components.json"),
        &json!({"runtime_build":f.before.current.runtime.build_id,"distribution":"local-candidate"}),
    ).unwrap();
    let local =
        manager::check_bundled(&f.root, &fake_for(&changed), &bundle, "prerelease", 27).unwrap();
    assert_eq!(local["update_available"], false);
    assert_eq!(local["plan"]["runtime"]["manual_update"], true);
    assert!(local["plan"]["instructions"].get("manual_update").is_none());
    // The offline distribution can reuse an earlier runtime, with a separate
    // SemVer label for its instruction bundle.
    write_json(
        &bundle.join("offline-components.json"),
        &json!({"runtime_build":f.before.current.runtime.build_id,"distribution":"v3.0.0","runtime_distribution":"v1.0.0"}),
    ).unwrap();
    let available = |candidate: &ReleaseManifest| {
        manager::check_bundled(&f.root, &fake_for(candidate), &bundle, "prerelease", 27).unwrap()["update_available"].clone()
    };
    let mut text = f.before.current.instructions.clone();
    text.version = "v1.0.0".into();
    write_json(&bundle.join("instructions/manifest.json"), &text).unwrap();
    let mut changed_text = release.clone();
    let mut files = default_files();
    files
        .get_mut("initialize.txt")
        .unwrap()
        .extend_from_slice(b"\nTarget text\n");
    changed_text.instructions = manifest("v2.0.0", &files);
    assert_eq!(
        (available(&changed), available(&changed_text)),
        (json!(true), json!(true))
    );
    // Legacy metadata has only the distribution as a runtime baseline.
    write_json(
        &bundle.join("offline-components.json"),
        &json!({"runtime_build":f.before.current.runtime.build_id,"distribution":"v3.0.0"}),
    )
    .unwrap();
    assert_eq!(available(&changed), false);
    assert!(manager::check_bundled(&f.root, &fake_for(&changed), &bundle, "stable", 27).is_err());
    assert!(
        manager::check_bundled(&f.root, &Fake(BTreeMap::new()), &bundle, "prerelease", 27).is_err()
    );
    changed.runtime.helper_protocol += 1;
    assert!(
        manager::check_bundled(&f.root, &fake_for(&changed), &bundle, "prerelease", 27).is_err()
    );
    assert_eq!(inventory(&f.root, 1024 * 1024 * 1024).unwrap(), before);
    assert!(!f.root.join("settings.json").exists() && !f.root.join("update.lock").exists());
    struct Racing<'a>(&'a Fake, &'a Path);
    impl Transport for Racing<'_> {
        fn get(&self, url: &str, limit: u64) -> Result<Vec<u8>> {
            fs::write(self.1.join("active.json"), b"external installation").unwrap();
            self.0.get(url, limit)
        }
    }
    let fake = fake_for(&release);
    assert!(
        manager::check_bundled(&f.root, &Racing(&fake, &f.root), &bundle, "prerelease", 27)
            .unwrap_err()
            .contains("installation changed")
    );
    assert_eq!(
        fs::read(f.root.join("active.json")).unwrap(),
        b"external installation"
    );
}
#[test]
fn update_before_install_explains_next_step_without_mutation() {
    use inkscape_mcp_rust::update::manager::{self, Component};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("missing-installation");
    for check in [true, false] {
        let error = manager::update(
            &root,
            &Fake(BTreeMap::new()),
            Component::Both,
            check,
            None,
            None,
            27,
        )
        .unwrap_err();
        assert!(error.contains("Choose Install first"), "{error}");
        assert!(!root.exists());
    }
}
impl Transport for Fake {
    fn get(&self, url: &str, limit: u64) -> Result<Vec<u8>> {
        let bytes = self.0.get(url).ok_or("fixture network failure")?.clone();
        if bytes.len() as u64 > limit {
            return Err("fixture byte limit".into());
        }
        Ok(bytes)
    }
}
#[test]
fn fixed_repository_discovery_checks_channels_old_releases_and_asset_hashes() {
    let f = fixture();
    let mut fake = Fake(BTreeMap::new());
    let release = ReleaseManifest {
        format: 1,
        tag: "v2".into(),
        prerelease: true,
        runtime: f.before.current.runtime.clone(),
        instructions: f.before.current.instructions.clone(),
        instruction_asset: Asset {
            name: "instructions.tar.gz".into(),
            identity: FileIdentity::of(b"archive"),
        },
        launcher_asset: Asset {
            name: "launcher.tar.gz".into(),
            identity: FileIdentity::of(b"launcher"),
        },
    };
    fake.0.insert("https://api.github.com/repos/P1oN/inkscape-mcp-server/releases?per_page=100&page=1".into(),serde_json::to_vec(&json!([{"tag_name":"v2","draft":false,"prerelease":true,"assets":[{"name":download::MANIFEST_ASSET}]},{"tag_name":"v1","draft":false,"prerelease":false,"assets":[]}])).unwrap());
    fake.0.insert(
        download::asset_url("v2", download::MANIFEST_ASSET).unwrap(),
        serde_json::to_vec(&release).unwrap(),
    );
    assert_eq!(
        download::discover(&fake, "prerelease", None).unwrap(),
        release
    );
    assert!(download::discover(&fake, "stable", None).is_err());
    assert!(
        download::discover(&fake, "stable", Some("v1"))
            .unwrap_err()
            .contains("old release")
    );
    fake.0.insert(
        download::asset_url("v2", "instructions.tar.gz").unwrap(),
        b"corrupt".to_vec(),
    );
    assert!(download::asset(&fake, "v2", &release.instruction_asset).is_err());
    for url in [
        "http://github.com/asset",
        "https://evil.test/asset",
        "https://github.com.evil.test/",
        "https://user@github.com/",
        "https://github.com:444/",
    ] {
        assert!(download::allowed(url).is_err());
    }
    assert!(download::allowed("https://release-assets.githubusercontent.com/asset").is_ok());
}

#[test]
fn publication_write_failure_restores_selector_and_skills() {
    let f = fixture();
    let after = next(&f);
    let skills = inventory(&f.settings.skills[0], 16 * 1024 * 1024).unwrap();
    // Fail the durable history write after skill moves and selector publication.
    fs::remove_dir(f.root.join("history")).unwrap();
    fs::write(f.root.join("history"), "owned write-failure fixture").unwrap();
    assert!(activate(&f.root, f.before.clone(), after, &f.settings, None).is_err());
    assert_eq!(selector(&f.root).unwrap(), f.before);
    assert_eq!(
        inventory(&f.settings.skills[0], 16 * 1024 * 1024).unwrap(),
        skills
    );
    assert!(!f.root.join("transaction.json").exists());
    probe(&f.root, &f.before.current, &f.settings).unwrap();
}

#[test]
fn startup_waits_for_brief_lock_and_contention_has_a_deadline() {
    use std::time::{Duration, Instant};
    let f = fixture();
    let lock = Lock::acquire(&f.root).unwrap();
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        drop(lock);
    });
    let start = Instant::now();
    inkscape_mcp_rust::client_management::probe(
        Command::new(env!("CARGO_BIN_EXE_inkscape-mcp-launcher"))
            .args(["--install-dir", f.root.to_str().unwrap()]),
        // Startup also verifies the full debug runtime inventory; use the package
        // acceptance budget independently of the much shorter lock deadline below.
        Duration::from_secs(30),
    )
    .unwrap();
    release.join().unwrap();
    assert!(start.elapsed() >= Duration::from_millis(100));
    let _lock = Lock::acquire(&f.root).unwrap();
    let start = Instant::now();
    assert!(Lock::acquire_wait(&f.root, Duration::from_millis(80)).is_err());
    assert!(start.elapsed() >= Duration::from_millis(80));
    assert!(start.elapsed() < Duration::from_secs(1));
    assert!(Lock::acquire(&f.root).is_err());
}

#[test]
fn removed_first_skill_is_skipped_and_remaining_skill_rolls_back() {
    let mut f = fixture();
    let first = f.settings.skills[0].clone();
    let second = first.parent().unwrap().join("second-skill");
    copy_tree(&first, &second, 16 * 1024 * 1024).unwrap();
    f.settings.skills.push(second.clone());
    let original = inventory(&second, 16 * 1024 * 1024).unwrap();
    fs::remove_dir_all(&first).unwrap();
    f.settings.validate().unwrap();
    let activation = activate(&f.root, f.before.clone(), next(&f), &f.settings, None).unwrap();
    assert!(activation.changed && activation.skills_changed);
    assert_eq!(activation.skipped_skills, vec![first.clone()]);
    assert_ne!(inventory(&second, 16 * 1024 * 1024).unwrap(), original);
    assert!(!first.exists());
    let restored = rollback(&f.root, &f.settings).unwrap();
    assert_eq!(restored.skipped_skills, vec![first.clone()]);
    assert_eq!(inventory(&second, 16 * 1024 * 1024).unwrap(), original);
    assert!(!first.exists());
    // A post-publication failure must use the same dense indices during recovery.
    let before = selector(&f.root).unwrap();
    fs::remove_dir_all(f.root.join("history")).unwrap();
    fs::write(f.root.join("history"), "owned write-failure fixture").unwrap();
    assert!(activate(&f.root, before.clone(), next(&f), &f.settings, None).is_err());
    assert_eq!(selector(&f.root).unwrap(), before);
    assert_eq!(inventory(&second, 16 * 1024 * 1024).unwrap(), original);
    assert!(!f.root.join("transaction.json").exists());
}

#[test]
fn rollback_preserves_removed_and_recreated_skills() {
    let f = fixture();
    let skill = &f.settings.skills[0];
    activate(&f.root, f.before.clone(), next(&f), &f.settings, None).unwrap();
    fs::remove_dir_all(skill).unwrap();
    let restored = rollback(&f.root, &f.settings).unwrap();
    assert!(restored.changed && !restored.skills_changed);
    assert_eq!(restored.skipped_skills, vec![skill.clone()]);
    assert!(!skill.exists());
    // Roll forward while missing, then recreate a user skill before rollback.
    rollback(&f.root, &f.settings).unwrap();
    mkdir(skill).unwrap();
    write(&skill.join("user.txt"), b"recreated by user").unwrap();
    let user = inventory(skill, 1024).unwrap();
    let restored = rollback(&f.root, &f.settings).unwrap();
    assert!(!restored.skills_changed);
    assert_eq!(restored.skipped_skills, vec![skill.clone()]);
    assert_eq!(inventory(skill, 1024).unwrap(), user);
}

#[test]
fn disconnected_client_is_removed_from_legacy_records() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let repo = root.join("source");
    mkdir(&repo.join(".inkscape-mcp-local")).unwrap();
    let home = root.join("home");
    mkdir(&home.join(".codex")).unwrap();
    let bin = root.join("bin");
    mkdir(&bin).unwrap();
    for client in ["codex", "claude"] {
        write(&bin.join(client), b"#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(bin.join(client), fs::Permissions::from_mode(0o700)).unwrap();
    }
    let record = repo.join(".inkscape-mcp-local/clients.json");
    write_json(&record, &vec!["codex", "claude"]).unwrap();
    for client in ["codex", "claude"] {
        let result = Command::new(env!("CARGO_BIN_EXE_inkscape-mcp-client"))
            .args([
                "--repo",
                repo.to_str().unwrap(),
                "--client",
                client,
                "disconnect",
            ])
            .env_clear()
            .env("HOME", &home)
            .env("CODEX_HOME", home.join(".codex"))
            .env("PATH", &bin)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let clients: Vec<String> = json(&record).unwrap();
        assert!(!clients.iter().any(|name| name == client));
    }
    assert!(!home.join(".claude.json").exists());
    assert!(!home.join(".codex/config.toml").exists());
}

#[test]
fn launcher_version_reports_verified_installed_bytes_instead_of_the_actor() {
    use std::os::unix::fs::PermissionsExt;
    let f = fixture();
    mkdir(&f.root.join("bin")).unwrap();
    let bytes = b"older installed launcher; must never execute";
    for name in ["inkscape-mcp", "inkscape-mcp-launcher"] {
        write(&f.root.join("bin").join(name), bytes).unwrap();
    }
    let mut saved = bootstrap_identity(bytes);
    saved.build_id = "older-bootstrap".into();
    saved.source_revision = "unknown".into();
    write_json(&f.root.join("bootstrap.json"), &saved).unwrap();
    let version = || {
        let output = Command::new(env!("CARGO_BIN_EXE_inkscape-mcp-launcher"))
            .args(["--version", "--install-dir"])
            .arg(&f.root)
            .arg("--json")
            .output()
            .unwrap();
        assert!(output.status.success());
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    // A matching hash alone cannot make an entry point launchable.
    assert_eq!(version()["bootstrap_damaged"], true);
    let entry = f.root.join("bin/inkscape-mcp");
    for path in [&entry, &f.root.join("bin/inkscape-mcp-launcher")] {
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let verified = version();
    assert_eq!(verified["launcher_build"], "older-bootstrap");
    assert_ne!(verified["installer_build"], verified["launcher_build"]);
    fs::write(&entry, b"changed launcher").unwrap();
    assert_ne!(
        fs::metadata(&entry).unwrap().permissions().mode() & 0o100,
        0
    );
    let damaged = version();
    assert!(damaged["launcher_build"].is_null());
    assert_eq!(damaged["bootstrap_damaged"], true);
}
