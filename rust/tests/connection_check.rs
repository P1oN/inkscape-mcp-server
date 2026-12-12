//! Exercise the real CLI in a disposable, deliberately untrusted installation.
use inkscape_mcp_rust::update::{install, instructions, manifests::*, storage::*};
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf, process::Command};

struct Profile {
    _temp: tempfile::TempDir,
    base: PathBuf,
    root: PathBuf,
}

impl Profile {
    fn empty() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let root = base.join("selected");
        Self {
            _temp: temp,
            base,
            root,
        }
    }

    fn cli(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_inkscape-mcp-launcher"));
        cmd.env_clear()
            .current_dir(&self.base)
            .env("HOME", self.base.join("home"))
            .env("CODEX_HOME", self.base.join("private profile"))
            .arg("connection-check");
        cmd
    }

    fn check(&self) -> Value {
        let before = inventory(&self.base, 8 * 1024 * 1024).unwrap();
        let out = self
            .cli()
            .arg("--install-dir")
            .arg(&self.root)
            .arg("--json")
            .output()
            .unwrap();
        assert!(out.status.success());
        assert!(out.stderr.is_empty());
        assert!(out.stdout.len() < 4096);
        let output = String::from_utf8(out.stdout).unwrap();
        assert!(!output.contains("sensitive") && !output.contains(self.base.to_str().unwrap()));
        assert_eq!(inventory(&self.base, 8 * 1024 * 1024).unwrap(), before);
        assert!(!self.root.join("update.lock").exists());
        serde_json::from_str(&output).unwrap()
    }

    fn legacy() -> Self {
        let f = Self::empty();
        let root = &f.root;
        let runtime = root.join("runtime/fixture");
        let workspace = f.base.join("drawings");
        let engine = f.base.join("engine");
        for path in [
            root.join("bin"),
            runtime.join("bin"),
            runtime.join("libexec/inkscape-mcp"),
            root.join("instructions"),
            f.base.join("home"),
            f.base.join("private profile"),
            workspace.clone(),
            engine.clone(),
        ] {
            mkdir(&path).unwrap();
        }
        let executable = b"#!/bin/sh\nprintf invoked > \"$0.unexpected\"\nexit 19\n";
        for path in [
            root.join("bin/inkscape-mcp"),
            root.join("bin/inkscape-mcp-launcher"),
            engine.join("inkscape"),
            runtime.join("bin/inkscape-mcp"),
        ] {
            write(&path, executable).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        }
        for name in ["client", "supervisor", "inx", "live"] {
            write(
                &runtime.join(format!("bin/inkscape-mcp-{name}")),
                b"fixture",
            )
            .unwrap();
        }
        write_json(
            &root.join("bootstrap.json"),
            &install::bootstrap_identity(executable),
        )
        .unwrap();
        write_json(
            &runtime.join("libexec/inkscape-mcp/package.json"),
            &json!({
                "build_info":{"build_id":"fixture","revision":"unknown"}
            }),
        )
        .unwrap();
        write_json(
            &runtime.join("FILES.json"),
            &inventory(&runtime, 1024 * 1024).unwrap(),
        )
        .unwrap();
        let files = instructions::default_files();
        let manifest = instructions::manifest("fixture", &files);
        let bundle = root.join("instructions").join(&manifest.content_id);
        for (name, bytes) in files {
            let file = bundle.join(name);
            mkdir(file.parent().unwrap()).unwrap();
            write(&file, &bytes).unwrap();
        }
        write_json(&bundle.join("manifest.json"), &manifest).unwrap();
        write_json(&root.join("active.json"), &json!({
            "format":1, "channel":"stable", "current":{"tag":"fixture","instructions":manifest,
            "runtime":{"format":1,"distribution_tag":"fixture","build_id":"fixture",
            "source_revision":"unknown","os":"macos","architecture":"aarch64",
            "minimum_os_major":15,"text_interface":TEXT_INTERFACE,"helper_protocol":HELPER_PROTOCOL,
            "launcher_minimum":1,"asset":Asset{name:"fixture.tar.gz".into(),identity:FileIdentity::of(b"fixture")}}}
        })).unwrap();
        write_json(
            &root.join("settings.json"),
            &json!({
                "legacy_skill_owner":root, "format":1, "skills":[],
                "environment":{"PATH":engine, "INKSCAPE_MCP_WORKSPACE_ROOTS":workspace,
                "INKSCAPE_MCP_LIVE_ENABLED":"true","INKSCAPE_MCP_ENGINE_MODE":"per_call",
                "SENTRY_DSN":"sensitive-monitoring-value"}
            }),
        )
        .unwrap();
        write(&workspace.join("original.svg"), b"sensitive drawing").unwrap();
        let launcher = root.join("bin/inkscape-mcp-launcher");
        let config = format!(
            "[mcp_servers.inkscape]\ncommand={:?}\nenv={{ TOKEN='sensitive-client-value' }}\n",
            launcher
        );
        write(
            &f.base.join("private profile/config.toml"),
            config.as_bytes(),
        )
        .unwrap();
        f
    }
}

fn status<'a>(report: &'a Value, name: &str) -> &'a str {
    report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == name)
        .unwrap()["status"]
        .as_str()
        .unwrap()
}

#[test]
fn requires_explicit_directory_and_json_without_update_options() {
    let profile = Profile::empty();
    for args in [
        vec!["--json"],
        vec!["--install-dir", "/unused"],
        vec!["--install-dir", "relative", "--json"],
        vec!["--install-dir", "/unused", "--json", "--client", "codex"],
        vec!["--install-dir", "/unused", "--json", "--check"],
        vec!["--install-dir", "/unused", "--json", "--channel", "stable"],
    ] {
        assert_eq!(
            profile.cli().args(args).output().unwrap().status.code(),
            Some(2)
        );
    }
    assert_eq!(profile.check()["status"], "error");
    assert!(!profile.root.exists());
}

#[test]
fn refuses_pending_recovery_without_creating_a_lock_or_reading_profiles() {
    let profile = Profile::empty();
    mkdir(&profile.root).unwrap();
    for name in [
        "transaction.json",
        "installation-journal.json",
        "manager-journal.json",
    ] {
        let journal = profile.root.join(name);
        write(&journal, b"sensitive interrupted changes").unwrap();
        let result = profile.check();
        assert_eq!(status(&result, "installation"), "error");
        assert!(
            result["checks"][0]["detail"]
                .as_str()
                .unwrap()
                .contains("Recover")
        );
        fs::remove_file(journal).unwrap();
    }
}

#[test]
fn checks_bindings_and_folders_and_never_starts_a_legacy_runtime() {
    let profile = Profile::legacy();
    let report = profile.check();
    assert_eq!(report["status"], "warning");
    for name in ["launcher", "runtime", "inkscape", "workspace", "codex"] {
        assert_eq!(status(&report, name), "ok", "{name}: {report}");
    }
    assert_eq!(status(&report, "signature"), "warning");
    assert_eq!(status(&report, "mcp"), "skipped");
    assert_eq!(status(&report, "claude"), "skipped");
    let entry = profile.root.join("bin/inkscape-mcp");
    fs::set_permissions(&entry, fs::Permissions::from_mode(0o600)).unwrap();
    fs::rename(profile.base.join("drawings"), profile.base.join("moved")).unwrap();
    fs::remove_file(profile.base.join("engine/inkscape")).unwrap();
    write(
        &profile.base.join("home/.claude.json"),
        b"sensitive malformed client configuration",
    )
    .unwrap();
    let config = profile.base.join("private profile/config.toml");
    write(
        &config,
        format!("{}enabled=false\n", fs::read_to_string(&config).unwrap()).as_bytes(),
    )
    .unwrap();
    let report = profile.check();
    for name in ["workspace", "launcher", "inkscape"] {
        assert_eq!(status(&report, name), "error");
    }
    assert_eq!(status(&report, "codex"), "warning");
    assert_eq!(status(&report, "claude"), "warning");
    assert_eq!(
        fs::metadata(entry).unwrap().permissions().mode() & 0o777,
        0o600
    );

    write(
        &profile.root.join("runtime/fixture/bin/inkscape-mcp"),
        b"changed",
    )
    .unwrap();
    let report = profile.check();
    assert_eq!(status(&report, "runtime"), "error");
    assert_eq!(status(&report, "mcp"), "skipped");
}
