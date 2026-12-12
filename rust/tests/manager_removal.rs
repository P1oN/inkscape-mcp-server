//! Management-specific options must never fall through to mutation of the default profile.
use std::process::Command;

#[test]
fn removal_and_cancellation_reject_ambiguous_arguments_before_accessing_a_profile() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("empty-installation");
    let dir = root.to_str().unwrap();
    for args in [
        vec!["uninstall", "--client", "codex"],
        vec!["uninstall", "--check"],
        vec!["uninstall", "--instructions"],
        vec!["uninstall", "--source", dir],
        vec!["uninstall", "--preparation", "a", "--preparation", "b"],
        vec!["manager-cancel", "--preparation", "a"],
        vec!["manager-online-cancel", "--install-dir", dir],
        vec![
            "manager-online-cancel",
            "--install-dir",
            dir,
            "--preparation",
            "a",
            "--parent-pid",
            "1",
        ],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_inkscape-mcp-launcher"))
            .env_clear()
            .env("HOME", home.path())
            .args(&args)
            .arg("--json")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        let reply: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(reply["ok"], false);
        assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 0);
    }
}
