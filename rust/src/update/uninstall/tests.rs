use super::*;
use crate::update::{
    install::{Pair, Selector, bootstrap_identity},
    installer, instructions,
    manifests::{Asset, HELPER_PROTOCOL, RuntimeManifest},
    storage::{inventory, mkdir, write, write_json},
};
use std::{os::unix::fs::symlink, process::Command};

struct Fixture {
    _temporary: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
    codex: PathBuf,
    skill: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temporary = tempfile::tempdir().unwrap();
        let home = temporary.path().canonicalize().unwrap();
        let root = home.join("Application Support/inkscape-mcp");
        let codex = home.join("codex");
        let skill = codex.join("skills/inkscape-mcp");
        let drawings = home.join("drawings");
        for dir in [
            "backups/legacy-configuration",
            "bin",
            "instructions",
            "history",
            "staging",
            "runtime-verification",
        ] {
            mkdir(&root.join(dir)).unwrap();
        }
        mkdir(&drawings).unwrap();
        write(&drawings.join("original.svg"), b"drawing").unwrap();
        drop(Lock::acquire(&root).unwrap());
        let launcher = b"synthetic launcher";
        for name in ["inkscape-mcp", "inkscape-mcp-launcher"] {
            installer::apply_file(&root.join("bin").join(name), launcher, 0o700).unwrap();
        }
        write_json(&root.join("bootstrap.json"), &bootstrap_identity(launcher)).unwrap();
        let runtime = root.join("runtime/test-build");
        mkdir(&runtime.join("bin")).unwrap();
        mkdir(&runtime.join("libexec/inkscape-mcp")).unwrap();
        for name in [
            "inkscape-mcp-client",
            "inkscape-mcp-supervisor",
            "inkscape-mcp-inx",
            "inkscape-mcp-live",
        ] {
            write(&runtime.join("bin").join(name), b"synthetic helper").unwrap();
        }
        write(&runtime.join("bin/inkscape-mcp"), b"synthetic runtime").unwrap();
        write_json(
            &runtime.join("libexec/inkscape-mcp/package.json"),
            &json!({"build_info":{"build_id":"test-build","revision":"unknown"}}),
        )
        .unwrap();
        write_json(
            &runtime.join("FILES.json"),
            &inventory(&runtime, 2 * 1024 * 1024).unwrap(),
        )
        .unwrap();
        let files = instructions::default_files();
        let instructions = instructions::manifest("test", &files);
        let dir = root.join("instructions").join(&instructions.content_id);
        for (name, data) in &files {
            mkdir(dir.join(name).parent().unwrap()).unwrap();
            write(&dir.join(name), data).unwrap();
        }
        write_json(&dir.join("manifest.json"), &instructions).unwrap();
        let selector = Selector {
            format: 1,
            previous: None,
            channel: "prerelease".into(),
            current: Pair {
                tag: "v0.1.12".into(),
                instructions,
                runtime: RuntimeManifest {
                    format: 1,
                    distribution_tag: "v0.1.12".into(),
                    build_id: "test-build".into(),
                    source_revision: "unknown".into(),
                    os: "macos".into(),
                    architecture: "aarch64".into(),
                    minimum_os_major: 15,
                    text_interface: 1,
                    helper_protocol: HELPER_PROTOCOL,
                    launcher_minimum: 2,
                    asset: Asset {
                        name: "test.tar.gz".into(),
                        identity: FileIdentity::of(b"test"),
                    },
                },
            },
        };
        write_json(&root.join("active.json"), &selector).unwrap();
        for base in [skill.clone(), skill.join(".inkscape-mcp-upstream")] {
            mkdir(&base.join("agents")).unwrap();
            for name in ["SKILL.md", "agents/openai.yaml"] {
                write(
                    &base.join(name),
                    &files[&format!("skills/inkscape-mcp/{name}")],
                )
                .unwrap();
            }
        }
        write(
            &skill.join(".inkscape-mcp-owner"),
            root.as_os_str().as_encoded_bytes(),
        )
        .unwrap();
        let settings = Settings {
            format: 1,
            legacy_skill_owner: root.clone(),
            skills: vec![skill.clone()],
            environment: [
                (
                    "INKSCAPE_MCP_WORKSPACE_ROOTS".into(),
                    drawings.to_str().unwrap().into(),
                ),
                ("INKSCAPE_MCP_ENGINE_MODE".into(), "per_call".into()),
                ("INKSCAPE_MCP_LIVE_ENABLED".into(), "false".into()),
                ("PATH".into(), "/bin".into()),
            ]
            .into(),
        };
        write_json(&root.join("settings.json"), &settings).unwrap();
        write_json(
            &root.join("backups/legacy-configuration/clients.json"),
            &["codex"],
        )
        .unwrap();
        for (name, path, original) in [
            (
                "codex",
                codex.join("config.toml"),
                "model = 'private'
",
            ),
            ("claude", home.join(".claude.json"), r#"{"key":"private"}"#),
        ] {
            let config = crate::client_management::installation_registration(
                name,
                original,
                &root.join("bin/inkscape-mcp-launcher"),
            )
            .unwrap();
            write(&path, config.as_bytes()).unwrap();
        }
        Self {
            _temporary: temporary,
            root,
            home,
            codex,
            skill,
        }
    }
    fn inspect(&self, root: &Path, settings: &Settings) -> Result<Clients> {
        clients::inspect_with(root, settings, &self.home, &self.codex)
    }
    fn review(&self) -> Result<Value> {
        review_with(&self.root, &|root, settings| self.inspect(root, settings))
    }
    fn apply(&self, plan: &Value) -> Result<Value> {
        apply_with(
            &self.root,
            plan["review_id"].as_str().unwrap(),
            &|root, settings| self.inspect(root, settings),
        )
    }
}

#[test]
fn read_only_review_and_explicit_removal_leave_a_private_recoverable_archive() {
    let f = Fixture::new();
    let before = inventory(&f.home, 8 * 1024 * 1024).unwrap();
    let plan = f.review().unwrap();
    assert_eq!(plan, f.review().unwrap());
    assert_eq!(plan["clients"], json!(["codex", "claude"]));
    assert_eq!(plan["skills"], json!([f.skill]));
    assert_eq!(plan["can_apply"], true);
    assert!(!plan.to_string().contains("model"));
    assert_eq!(before, inventory(&f.home, 8 * 1024 * 1024).unwrap());
    let result = f.apply(&plan).unwrap();
    assert_eq!(result["uninstalled"], true);
    let archive = PathBuf::from(result["archive"].as_str().unwrap());
    assert_eq!(state::metadata(&archive).unwrap().mode() & 0o777, 0o700);
    assert!(!f.root.exists() && !f.skill.exists());
    for (original, saved) in [
        ("codex/config.toml", "codex.before"),
        (".claude.json", "claude.before"),
        ("codex/skills/inkscape-mcp/SKILL.md", "skill-0/SKILL.md"),
        (
            "Application Support/inkscape-mcp/active.json",
            "installation/active.json",
        ),
    ] {
        assert_eq!(
            FileIdentity::of(&fs::read(archive.join(saved)).unwrap()),
            before[original]
        );
    }
    let codex = fs::read_to_string(f.codex.join("config.toml")).unwrap();
    assert_eq!(
        codex.parse::<toml::Table>().unwrap()["model"].as_str(),
        Some("private")
    );
    assert!(
        crate::client_management::installation_entry("codex", &codex)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        storage::json::<Value>(&f.home.join(".claude.json")).unwrap()["key"],
        "private"
    );
    assert_eq!(
        fs::read(f.home.join("drawings/original.svg")).unwrap(),
        b"drawing"
    );
    assert!(f.apply(&plan).is_err());
    assert!(!f.root.exists());
}

#[test]
fn confirmation_binds_to_settings_skills_and_reviewed_paths() {
    let f = Fixture::new();
    let stale = f.review().unwrap();
    write(&f.skill.join("SKILL.md"), b"customized").unwrap();
    assert!(f.apply(&stale).is_err());
    let stale = f.review().unwrap();
    write(&f.home.join(".claude.json"), b"{}").unwrap();
    assert!(f.apply(&stale).is_err());
    let plan = f.review().unwrap();
    assert_eq!(plan["preserved_skills"], json!([f.skill]));
    assert!(f.apply(&json!({"review_id": "yes"})).is_err());
    let archive = PathBuf::from(plan["archive"].as_str().unwrap());
    mkdir(&archive).unwrap();
    assert!(f.apply(&plan).is_err());
    assert_eq!(fs::read_dir(&archive).unwrap().count(), 0);
    let fresh = f.review().unwrap();
    f.apply(&fresh).unwrap();
    assert_eq!(fs::read(f.skill.join("SKILL.md")).unwrap(), b"customized");
}

#[test]
fn running_runtime_or_update_blocks_application_without_touching_clients() {
    // Run only this inert test in the synthetic installation. Copying a
    // platform executable outside its signed location is unreliable on macOS.
    if std::env::var_os("INKSCAPE_TEST_UNINSTALL_BUSY").is_some() {
        std::thread::sleep(std::time::Duration::from_secs(60));
        return;
    }
    let f = Fixture::new();
    let runtime = f.root.join("runtime/test-build");
    let child_exe = runtime.join("bin/test-session");
    fs::copy(std::env::current_exe().unwrap(), &child_exe).unwrap();
    let mut files = inventory(&runtime, 128 * 1024 * 1024).unwrap();
    files.remove("FILES.json");
    write_json(&runtime.join("FILES.json"), &files).unwrap();
    let mut child = Command::new(child_exe)
        .env_clear()
        .env("INKSCAPE_TEST_UNINSTALL_BUSY", "1")
        .args(["--exact", "update::uninstall::tests::running_runtime_or_update_blocks_application_without_touching_clients"])
        .spawn()
        .unwrap();
    let busy = f.review();
    let result = busy.as_ref().map(|plan| f.apply(plan));
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(result.unwrap().unwrap_err().contains("Close active"));
    let plan = busy.unwrap();
    assert_eq!(plan["can_apply"], false);
    assert_eq!(plan["active_connections"], true);
    let lock = Lock::acquire(&f.root).unwrap();
    assert!(f.apply(&plan).is_err());
    assert!(f.skill.exists() && !Path::new(plan["archive"].as_str().unwrap()).exists());
    drop(lock);
    f.apply(&plan).unwrap();
}

#[test]
fn unknown_data_unfinished_journals_links_and_overlapping_workspaces_block_review() {
    let f = Fixture::new();
    let backup = f
        .root
        .join("backups")
        .join(uuid::Uuid::new_v4().to_string());
    mkdir(&backup).unwrap();
    write(&backup.join("before-0"), b"original version").unwrap();
    f.review().unwrap();
    write(&backup.join("user.svg"), b"custom drawing").unwrap();
    assert!(f.review().is_err());
    fs::remove_file(backup.join("user.svg")).unwrap();
    for name in [
        "original.svg",
        "backups/other",
        "transaction.json",
        "manager-journal.json",
        "installation-journal.json",
        "runtime/test-build/user.svg",
    ] {
        let path = f.root.join(name);
        write(&path, b"protected").unwrap();
        assert!(f.review().is_err(), "{name}");
        assert_eq!(fs::read(&path).unwrap(), b"protected");
        fs::remove_file(path).unwrap();
    }
    let link = f.root.join("manager-last.json");
    symlink(f.home.join("drawings/original.svg"), &link).unwrap();
    assert!(f.review().is_err());
    fs::remove_file(&link).unwrap();
    let path = f.root.join("settings.json");
    let mut settings: Settings = storage::json(&path).unwrap();
    settings.environment.insert(
        "INKSCAPE_MCP_WORKSPACE_ROOTS".into(),
        f.root.join("history").display().to_string(),
    );
    write_json(&path, &settings).unwrap();
    assert!(f.review().unwrap_err().contains("workspace"));
}

#[test]
fn failure_after_partial_application_restores_both_profiles_and_skills() {
    let f = Fixture::new();
    let before = inventory(&f.home, 8 * 1024 * 1024).unwrap();
    let plan = f.review().unwrap();
    let inspect = |root: &Path, settings: &Settings| {
        if !f.skill.exists() {
            return Err("injected failure before final rename".into());
        }
        f.inspect(root, settings)
    };
    let error = apply_with(&f.root, plan["review_id"].as_str().unwrap(), &inspect).unwrap_err();
    assert!(error.contains("injected failure"), "{error}");
    for (path, identity) in before {
        assert_eq!(
            FileIdentity::of(&fs::read(f.home.join(path)).unwrap()),
            identity
        );
    }
    let retry = f.review().unwrap();
    assert_ne!(plan["archive"], retry["archive"]);
    f.apply(&retry).unwrap();
}

#[test]
fn rollback_never_replaces_an_intervening_profile_edit_or_permission_change() {
    for change_mode in [false, true] {
        let f = Fixture::new();
        let config = f.codex.join("config.toml");
        let original = fs::read(&config).unwrap();
        let plan = f.review().unwrap();
        let inspect = |root: &Path, settings: &Settings| {
            if !f.skill.exists() {
                if change_mode {
                    fs::set_permissions(&config, fs::Permissions::from_mode(0o400)).unwrap();
                } else {
                    write(&config, b"model = 'new user edit'\n").unwrap();
                }
                return Err("injected failure during confirmation".into());
            }
            f.inspect(root, settings)
        };
        let error = apply_with(&f.root, plan["review_id"].as_str().unwrap(), &inspect).unwrap_err();
        assert!(error.contains("recovery incomplete"), "{error}");
        assert!(f.skill.exists() && f.root.is_dir());
        if change_mode {
            assert_eq!(state::metadata(&config).unwrap().mode() & 0o777, 0o400);
        } else {
            assert_eq!(fs::read(&config).unwrap(), b"model = 'new user edit'\n");
        }
        let archive = Path::new(plan["archive"].as_str().unwrap());
        assert_eq!(fs::read(archive.join("codex.before")).unwrap(), original);
    }
}

#[test]
fn pending_manager_stage_requires_completion_or_cancellation() {
    const CASE: &str = "INKSCAPE_TEST_PENDING_STAGE";
    if std::env::var_os(CASE).is_none() {
        let home = tempfile::tempdir().unwrap();
        let synthetic = home.path().canonicalize().unwrap();
        let result = Command::new(std::env::current_exe().unwrap())
            .env_clear().env(CASE, &synthetic).env("HOME", &synthetic)
            .args(["--exact", "update::uninstall::tests::pending_manager_stage_requires_completion_or_cancellation"])
            .output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stdout)
        );
        return;
    }
    let f = Fixture::new();
    assert_eq!(std::env::var_os(CASE), std::env::var_os("HOME"));
    let parent = PathBuf::from(std::env::var_os(CASE).unwrap()).join("Applications");
    let id = uuid::Uuid::new_v4().to_string();
    let stage = parent.join(format!(".inkscape-mcp-manager-stage-{id}.app"));
    mkdir(&stage).unwrap();
    let plan = json!({
        "format": 1, "id": id, "source": f.home.join("source"), "stage": stage,
        "target": parent.join("Inkscape MCP Manager.app"),
        "backup": parent.join(format!(".inkscape-mcp-manager-backup-{id}.app")),
        "before": null, "after": {}
    });
    write_json(&f.root.join("manager-prepared.json"), &plan).unwrap();
    assert!(f.review().unwrap_err().contains("Finish or cancel"));
    fs::remove_dir(stage).unwrap();
    f.review().unwrap();
}

// Stop at a durable boundary and drop every in-memory rollback handle. Only
// the files that survive a terminated helper are available to the next review.
fn interrupted(f: &Fixture, boundary: usize) -> Value {
    let plan = prepare(&f.root, &|r, s| f.inspect(r, s)).unwrap();
    plan.backup(&f.root).unwrap();
    let staged: Vec<_> = plan
        .clients
        .bindings
        .iter()
        .zip(&plan.originals)
        .map(|(binding, original)| original.stage(&binding.path, &binding.after).unwrap())
        .collect();
    recovery::Journal::begin(
        &f.root,
        &plan,
        staged.iter().map(|(_, p)| p.clone()).collect(),
    )
    .unwrap();
    for ((binding, original), stage) in plan
        .clients
        .bindings
        .iter()
        .zip(&plan.originals)
        .zip(staged)
        .take(boundary)
    {
        original.publish(&binding.path, stage).unwrap();
    }
    if boundary > plan.clients.bindings.len() {
        move_directory(&f.skill, &plan.skill_backup(0)).unwrap();
    }
    plan.summary
}

#[test]
fn manager_download_excludes_removal_but_keeps_offline_launch_available() {
    let f = Fixture::new();
    let review = f.review().unwrap();
    let before = inventory(&f.home, 8 * 1024 * 1024).unwrap();
    let downloading = Lock::staging(&f.root).unwrap();
    drop(Lock::acquire(&f.root).unwrap());
    assert!(f.review().is_err());
    assert!(f.apply(&review).is_err());
    assert_eq!(before, inventory(&f.home, 8 * 1024 * 1024).unwrap());
    drop(downloading);
    assert_eq!(f.review().unwrap()["review_id"], review["review_id"]);
}

#[test]
fn each_interrupted_removal_boundary_requires_a_separate_recovery_review() {
    for boundary in 0..=3 {
        let f = Fixture::new();
        let original = inventory(&f.home, 8 * 1024 * 1024).unwrap();
        let removal = interrupted(&f, boundary);
        let interrupted = inventory(&f.home, 8 * 1024 * 1024).unwrap();
        assert!(
            Lock::acquire(&f.root)
                .err()
                .unwrap()
                .contains("Removal was interrupted")
        );
        let review = f.review().unwrap();
        assert_eq!(review["recovery_required"], true);
        assert_eq!(review["archive"], removal["archive"]);
        assert_ne!(review["review_id"], removal["review_id"]);
        assert_eq!(
            review["client_paths"].as_array().unwrap().len(),
            boundary.min(2)
        );
        assert_eq!(
            review["skills"].as_array().unwrap().len(),
            usize::from(boundary == 3)
        );
        assert!(f.apply(&removal).is_err());
        assert_eq!(interrupted, inventory(&f.home, 8 * 1024 * 1024).unwrap());
        let result = f.apply(&review).unwrap();
        assert_eq!(result["recovered"], true);
        assert_eq!(result["uninstalled"], false);
        assert!(!f.root.join(recovery::JOURNAL).exists());
        drop(Lock::acquire(&f.root).unwrap());
        assert!(f.apply(&review).is_err());
        for (path, identity) in &original {
            assert_eq!(
                &FileIdentity::of(&fs::read(f.home.join(path)).unwrap()),
                identity
            );
        }
        let next = f.review().unwrap();
        assert_ne!(next["archive"], removal["archive"]);
        assert_eq!(next["clients"], json!(["codex", "claude"]));
    }
}

#[test]
fn recovery_rechecks_the_remaining_work_after_another_interruption() {
    let f = Fixture::new();
    let removal = interrupted(&f, 3);
    let stale = f.review().unwrap();
    let archive = PathBuf::from(removal["archive"].as_str().unwrap());
    move_directory(&archive.join("skill-0"), &f.skill).unwrap();
    write(
        &f.codex.join("config.toml"),
        &fs::read(archive.join("codex.before")).unwrap(),
    )
    .unwrap();
    let restored = state::metadata(&f.codex.join("config.toml")).unwrap().ino();
    assert!(f.apply(&stale).is_err());
    let remaining = f.review().unwrap();
    assert_eq!(remaining["skills"], json!([]));
    assert_eq!(remaining["clients"], json!(["claude"]));
    assert_eq!(
        remaining["client_paths"],
        json!([f.home.join(".claude.json")])
    );
    let retried = recovery::load(&f.root, &|root, settings| {
        clients::inspect_with(root, settings, &f.home, &f.codex)
    })
    .unwrap();
    for expected in [&f.codex, &f.home, &archive, f.skill.parent().unwrap()] {
        let sync = retried.sync_parents(|path| {
            if path == expected {
                Err("simulated sync failure".into())
            } else {
                Ok(())
            }
        });
        assert_eq!(sync.unwrap_err(), "simulated sync failure");
        assert!(f.root.join(recovery::JOURNAL).is_file());
    }
    f.apply(&remaining).unwrap();
    assert_eq!(
        state::metadata(&f.codex.join("config.toml")).unwrap().ino(),
        restored
    );
}

#[test]
fn interrupted_removal_never_uses_a_replaced_archive_root_profile_or_skill() {
    for scenario in [
        "archive", "root", "backup", "manifest", "skill", "profile", "mode", "marker",
    ] {
        let f = Fixture::new();
        let removal = interrupted(&f, 3);
        let review = f.review().unwrap();
        let archive = PathBuf::from(removal["archive"].as_str().unwrap());
        let profile = f.home.join(".claude.json");
        match scenario {
            "archive" | "root" => {
                let path = if scenario == "archive" {
                    &archive
                } else {
                    &f.root
                };
                let saved = f.home.join("saved");
                fs::rename(path, &saved).unwrap();
                fs::DirBuilder::new().mode(0o700).create(path).unwrap();
                for entry in fs::read_dir(&saved).unwrap() {
                    let entry = entry.unwrap();
                    fs::rename(entry.path(), path.join(entry.file_name())).unwrap();
                }
            }
            "backup" => write(&archive.join("claude.before"), b"{}").unwrap(),
            "manifest" => write(&archive.join("manifest.json"), b"{}").unwrap(),
            "skill" => write(&archive.join("skill-0/notes.svg"), b"private").unwrap(),
            "profile" => write(&profile, &fs::read(&profile).unwrap()).unwrap(),
            "mode" => fs::set_permissions(&profile, fs::Permissions::from_mode(0o400)).unwrap(),
            "marker" => write(&f.root.join(recovery::JOURNAL), b"{}").unwrap(),
            _ => unreachable!(),
        }
        let before = inventory(&f.home, 8 * 1024 * 1024).unwrap();
        assert!(f.review().is_err(), "{scenario}");
        assert!(f.apply(&review).is_err(), "{scenario}");
        assert_eq!(
            inventory(&f.home, 8 * 1024 * 1024).unwrap(),
            before,
            "{scenario}"
        );
    }
}

fn migrated_manager(f: &Fixture, retained: bool) -> PathBuf {
    use crate::update::manager_release as manager;
    let settings = f.root.join("settings.json");
    let mut saved: Settings = storage::json(&settings).unwrap();
    saved.legacy_skill_owner = f.home.join("source");
    write_json(&settings, &saved).unwrap();
    let mut runtime = f.root.join("runtime/test-build");
    if retained {
        let older = f.root.join("runtime/migrated");
        storage::copy_tree(&runtime, &older, 1024 * 1024).unwrap();
        runtime = older;
    }
    let relative = Path::new("management").join(manager::APP);
    let original = runtime.join(&relative);
    for name in [manager::EXECUTABLE, manager::HELPER] {
        let path = original.join(name);
        mkdir(path.parent().unwrap()).unwrap();
        installer::apply_file(&path, b"synthetic executable", 0o700).unwrap();
    }
    write(&original.join("Contents/Info.plist"), br#"<?xml version="1.0"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>org.inkscape-mcp.manager</string></dict></plist>"#).unwrap();
    write_json(
        &runtime.join("libexec/inkscape-mcp/package.json"),
        &json!({"build_info":{"build_id":runtime.file_name().unwrap().to_str().unwrap(),"revision":"unknown"},"management_app":relative}),
    ).unwrap();
    let mut files = inventory(&runtime, 1024 * 1024).unwrap();
    files.remove("FILES.json");
    write_json(&runtime.join("FILES.json"), &files).unwrap();
    let app = f.root.join(manager::APP);
    storage::copy_tree(&original, &app, 16 * 1024 * 1024).unwrap();
    app
}

#[test]
fn migrated_manager_requires_a_matching_current_or_retained_package() {
    for retained in [false, true] {
        let f = Fixture::new();
        let app = migrated_manager(&f, retained);
        let files = inventory(&app, 1024 * 1024).unwrap();
        let plan = f.review().unwrap();
        f.apply(&plan).unwrap();
        let archived = Path::new(plan["archive"].as_str().unwrap())
            .join("installation")
            .join(app.file_name().unwrap());
        assert_eq!(inventory(&archived, 1024 * 1024).unwrap(), files);
    }
}

#[test]
fn migrated_manager_never_authorizes_a_changed_or_unrelated_bundle() {
    use crate::update::manager_release as manager;
    for scenario in [
        "added",
        "empty",
        "changed",
        "permissions",
        "link",
        "unrelated",
        "unverified",
    ] {
        let f = Fixture::new();
        let app = migrated_manager(&f, true);
        let stale = f.review().unwrap();
        match scenario {
            "added" => write(&app.join("notes.svg"), b"keep").unwrap(),
            "empty" => mkdir(&app.join("personal")).unwrap(),
            "changed" => write(&app.join(manager::EXECUTABLE), b"changed").unwrap(),
            "permissions" => {
                fs::set_permissions(app.join(manager::HELPER), fs::Permissions::from_mode(0o755))
                    .unwrap()
            }
            "link" => symlink(f.home.join("drawings"), app.join("personal")).unwrap(),
            "unrelated" => {
                let path = f.root.join("settings.json");
                let mut settings: Settings = storage::json(&path).unwrap();
                settings.legacy_skill_owner = f.root.clone();
                write_json(&path, &settings).unwrap();
            }
            "unverified" => write(&f.root.join("runtime/migrated/FILES.json"), b"{}").unwrap(),
            _ => unreachable!(),
        }
        assert!(f.review().is_err(), "{scenario}");
        assert!(f.apply(&stale).is_err(), "{scenario}");
        assert!(app.is_dir() && f.skill.is_dir());
        assert!(!Path::new(stale["archive"].as_str().unwrap()).exists());
    }
}

#[test]
fn migrated_manager_helper_cannot_archive_its_own_application() {
    const CASE: &str = "INKSCAPE_TEST_MIGRATED_HELPER";
    if let Some(root) = std::env::var_os(CASE) {
        assert!(state::idle(Path::new(&root)).is_err());
        return;
    }
    let f = Fixture::new();
    let helper = f
        .root
        .join(crate::update::manager_release::APP)
        .join(crate::update::manager_release::HELPER);
    mkdir(helper.parent().unwrap()).unwrap();
    fs::copy(std::env::current_exe().unwrap(), &helper).unwrap();
    let status = Command::new(helper)
        .env_clear()
        .env(CASE, &f.root)
        .args([
            "--exact",
            "update::uninstall::tests::migrated_manager_helper_cannot_archive_its_own_application",
        ])
        .status()
        .unwrap();
    assert!(status.success());
}
