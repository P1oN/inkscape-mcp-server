//! Offline connection checks. Never start a discovered client command, launch
//! Inkscape, recover an installation or authorize a new runtime.
use super::manifests::{FileIdentity, InstructionManifest, Result};
use super::{install, installer, instructions, manager_release, ownership, storage};
use crate::{client_management, runtime_layout};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    env, fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc,
    time::Duration,
};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Skipped,
    Ok,
    Warning,
    Error,
}
use Status::{Error, Skipped, Warning};

#[derive(Serialize)]
struct Check {
    name: &'static str,
    status: Status,
    detail: &'static str,
}

#[derive(Serialize)]
pub struct Report {
    status: Status,
    checks: Vec<Check>,
}

impl Report {
    fn installation(status: Status, detail: &'static str) -> Self {
        let mut report = Self {
            status,
            checks: Vec::new(),
        };
        report.add("installation", status, detail);
        report
    }

    fn add(&mut self, name: &'static str, status: Status, detail: &'static str) {
        self.status = self.status.max(status);
        self.checks.push(Check {
            name,
            status,
            detail,
        });
    }

    fn clients(&mut self, root: &Path) {
        let bindings = client_management::installation_bindings().unwrap_or_default();
        let unconfigured = bindings.iter().all(|b| matches!(b.entry, Ok(None)));
        for name in ["codex", "claude"] {
            let Some(binding) = bindings.iter().find(|b| b.name == name) else {
                self.add(name, Warning, "Could not locate the client profile.");
                continue;
            };
            match &binding.entry {
                Err(_) => self.add(name, Warning, "Check the client configuration file."),
                Ok(None) => self.add(
                    name,
                    if unconfigured { Warning } else { Skipped },
                    "No registration in this profile.",
                ),
                Ok(Some(entry)) => {
                    let binding = ownership::assess(root, Some(entry), &binding.skill);
                    if binding.status != "selected" {
                        self.add(
                            name,
                            Warning,
                            "Registration does not match this installation.",
                        );
                    } else if entry.get("enabled").is_some_and(|v| v != true)
                        || entry.get("disabled").is_some_and(|v| v != false)
                    {
                        self.add(name, Warning, "This registration is disabled.");
                    } else {
                        self.add(
                            name,
                            Status::Ok,
                            "Registration matches. Session status is unknown.",
                        );
                    }
                }
            }
        }
    }

    fn prerequisites(&mut self, root: &Path, settings: &install::Settings) {
        // doctor runs Inkscape even for a version check. Inspect only the
        // executable the saved PATH would select, without a system fallback.
        if installer::saved_engine(settings).is_some_and(|engine| {
            !engine.starts_with(root) && installer::external_engine(&engine).is_ok()
        }) {
            self.add(
                "inkscape",
                Status::Ok,
                "Executable found. Version was not checked.",
            );
        } else {
            self.add(
                "inkscape",
                Error,
                "Choose an accessible Inkscape executable.",
            );
        }
        let roots = &settings.environment["INKSCAPE_MCP_WORKSPACE_ROOTS"];
        if env::split_paths(roots).all(|path| {
            !path.starts_with(root)
                && !root.starts_with(&path)
                && instructions::guarded(&path).is_ok()
                && fs::metadata(&path)
                    .is_ok_and(|m| m.is_dir() && m.permissions().mode() & 0o500 == 0o500)
                && fs::read_dir(&path).is_ok()
        }) {
            self.add(
                "workspace",
                Status::Ok,
                "All saved folders are readable. No write test ran.",
            );
        } else {
            self.add(
                "workspace",
                Error,
                "Check the location and permissions of each saved folder.",
            );
        }
    }
}

fn pending(root: &Path) -> bool {
    ["manager-journal.json", "installation-journal.json", "transaction.json"].iter().any(|name| {
        !matches!(fs::symlink_metadata(root.join(name)), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
    })
}

struct Probe {
    _temp: tempfile::TempDir,
    private: PathBuf,
    inventory: FileIdentity,
    binary: PathBuf,
    bundle: PathBuf,
}

impl Probe {
    // Never reopen installed code or instructions for execution. Capture the
    // exact app subset of FILES.json (debug symbols may be outside the app)
    // and keep the private directory alive through the entire handshake.
    fn snapshot(root: &Path, pair: &install::Pair) -> Result<Self> {
        let probe = Self::copy_inputs(
            &install::runtime_path(root, pair)?,
            &install::instruction_path(root, pair)?,
            &pair.instructions,
        )?;
        install::verify_runtime_contents(&probe.private, &pair.runtime, true)?;
        let app = probe.private.join(runtime_layout::RUNTIME_APP);
        if !runtime_app(&app) || !trusted(&app) || !trusted(&probe.binary) {
            return Err("diagnostic runtime publisher mismatch".into());
        }
        Ok(probe)
    }

    fn copy_inputs(
        source: &Path,
        instructions: &Path,
        manifest: &InstructionManifest,
    ) -> Result<Self> {
        let temp = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()
            .map_err(|e| e.to_string())?;
        let private = temp.path().canonicalize().map_err(|e| e.to_string())?;
        let files = instructions::read(&source.join("FILES.json"), 2 * 1024 * 1024)?;
        let mut expected: BTreeMap<String, FileIdentity> =
            serde_json::from_slice(&files).map_err(|e| e.to_string())?;
        let app = runtime_layout::RUNTIME_APP;
        expected.retain(|name, _| Path::new(name).starts_with(app));
        storage::copy_tree(&source.join(app), &private.join(app), 1024 * 1024 * 1024)?;
        if storage::inventory(&private, 1024 * 1024 * 1024)? != expected {
            return Err("diagnostic runtime snapshot differs".into());
        }
        let library = private.join(app).join("Contents/Resources");
        if runtime_layout::library(&private) != library {
            return Err("diagnostic runtime layout changed".into());
        }
        let bundle = private.join("instructions");
        storage::copy_tree(instructions, &bundle, 2 * 1024 * 1024 + 64 * 1024)?;
        if instructions::Instructions::load(&bundle)?.manifest != *manifest {
            return Err("diagnostic instruction snapshot differs".into());
        }
        storage::mkdir(&private.join("home"))?;
        Ok(Self {
            _temp: temp,
            private,
            inventory: FileIdentity::of(&files),
            binary: runtime_layout::binary(&library, "inkscape-mcp"),
            bundle,
        })
    }

    fn run(&self) -> bool {
        // The server sweeps its workspace on startup. Use a disposable empty
        // root and never inherit monitoring credentials or user profile paths.
        let home = &self.private.join("home");
        let Ok(workspace) = env::join_paths([home]) else {
            return false;
        };
        let mut command = Command::new(&self.binary);
        command
            .env_clear()
            .current_dir(home)
            .env("HOME", home)
            .env("TMPDIR", home)
            .env("PATH", "/usr/bin:/bin")
            .env("INKSCAPE_MCP_WORKSPACE_ROOTS", workspace)
            .env("INKSCAPE_MCP_INSTRUCTION_BUNDLE", &self.bundle)
            .env("INKSCAPE_MCP_LIVE_ENABLED", "false");
        client_management::probe(&mut command, Duration::from_secs(3)).is_ok()
    }
}

fn trusted(path: &Path) -> bool {
    client_management::signature_team(path)
        .is_ok_and(|team| team.as_deref() == Some(manager_release::PUBLISHER))
}

fn runtime_app(app: &Path) -> bool {
    let Ok(info) = instructions::read(&app.join("Contents/Info.plist"), 1024 * 1024) else {
        return false;
    };
    let Ok(plist) = plist::Value::from_reader(std::io::Cursor::new(info)) else {
        return false;
    };
    plist.as_dictionary().is_some_and(|values| {
        values
            .get("CFBundleIdentifier")
            .and_then(plist::Value::as_string)
            == Some("org.inkscape-mcp.runtime")
            && values
                .get("CFBundleExecutable")
                .and_then(plist::Value::as_string)
                == Some("inkscape-mcp")
    })
}

// Only a verified Runtime app may be launched. A legacy package can pass an
// inventory check using its own FILES.json without proving its publisher.
fn runtime(root: &Path, selected: &install::Selector, report: &mut Report) -> Option<Probe> {
    let pair = &selected.current;
    let installed = install::installation_report(root, selected);
    let launcher = root.join("bin/inkscape-mcp-launcher");
    let launcher_ok = if installed["bootstrap_damaged"] == true {
        report.add("launcher", Error, "Repair the permanent launcher.");
        false
    } else if installed["launcher_build"].is_null() {
        report.add(
            "launcher",
            Warning,
            "No saved identity for this legacy launcher.",
        );
        false
    } else {
        report.add(
            "launcher",
            Status::Ok,
            "Both entry points match the saved launcher.",
        );
        true
    };
    if install::validate_pair(root, pair).is_err() {
        report.add(
            "runtime",
            Error,
            "Runtime or instruction verification failed.",
        );
        report.add(
            "signature",
            Skipped,
            "The selected files could not be verified.",
        );
        return None;
    }
    report.add(
        "runtime",
        Status::Ok,
        "Runtime files and selected instructions verified.",
    );
    let path = install::runtime_path(root, pair).ok()?;
    let app = path.join(runtime_layout::RUNTIME_APP);
    let library = runtime_layout::library(&path);
    if !cfg!(target_os = "macos") || library != app.join("Contents/Resources") {
        report.add(
            "signature",
            Warning,
            "No Developer ID verification for this layout.",
        );
        return None;
    }
    let Ok(probe) = Probe::snapshot(root, pair) else {
        report.add(
            "signature",
            Error,
            "Could not verify a private Runtime copy.",
        );
        return None;
    };
    report.add(
        "signature",
        Status::Ok,
        "Runtime Developer ID matches the publisher.",
    );
    if !launcher_ok {
        report.add("receipt", Skipped, "Launcher identity is unavailable.");
        return None;
    }
    if !trusted(&launcher) || install::check_launcher_receipt(root, pair, &probe.inventory).is_err()
    {
        report.add(
            "receipt",
            Error,
            "Check launcher signing and Runtime authorization.",
        );
        return None;
    }
    report.add(
        "receipt",
        Status::Ok,
        "The permanent launcher has a matching Runtime receipt.",
    );
    Some(probe)
}

fn inspect(root: &Path) -> (Report, Option<Probe>) {
    let stop = |reason| (Report::installation(Error, reason), None);
    if instructions::guarded(root).is_err() || !root.is_dir() {
        return stop("Choose an existing, accessible installation folder.");
    }
    if pending(root) {
        return stop("An update is unfinished. Recover the installation first.");
    }
    let Ok(selected) = install::selector(root) else {
        return stop("No readable installation. Check the selected folder or install first.");
    };
    let settings_path = root.join("settings.json");
    let settings = storage::json::<install::Settings>(&settings_path);
    let Ok(settings) = settings.and_then(|s| s.validate().map(|_| s)) else {
        return stop("The saved connection settings are missing or invalid.");
    };
    let mut report = Report::installation(Status::Ok, "Installation and settings found.");
    report.prerequisites(root, &settings);
    report.clients(root);
    let probe = runtime(root, &selected, &mut report);
    if pending(root)
        || install::selector(root).as_ref() != Ok(&selected)
        || storage::json::<install::Settings>(&settings_path).as_ref() != Ok(&settings)
    {
        return stop("Installation changed during inspection. Check again.");
    }
    (report, probe)
}

pub fn check(root: &Path) -> Report {
    // A stalled volume or signature tool must not block Manager indefinitely.
    // No runtime can start in this worker, even if the caller times out.
    let root = root.to_owned();
    let (sender, receiver) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let _ = sender.send(inspect(&root));
    });
    let Ok((mut report, probe)) = receiver.recv_timeout(Duration::from_secs(15)) else {
        return Report::installation(
            Error,
            "Inspection timed out. Check folder access and retry.",
        );
    };
    match probe {
        Some(probe) if probe.run() => {
            report.add("mcp", Status::Ok, "MCP responded in a temporary workspace.")
        }
        Some(_) => report.add("mcp", Error, "Runtime startup or the MCP check failed."),
        None => report.add(
            "mcp",
            Skipped,
            "The required installation checks did not pass.",
        ),
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use storage::{mkdir, write, write_json};

    #[test]
    fn private_inputs_survive_replacement_of_installation_parent() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let root = base.join("installed");
        let runtime = root.join("runtime");
        let contents = runtime.join(runtime_layout::RUNTIME_APP).join("Contents");
        let binary = contents.join("MacOS/inkscape-mcp");
        mkdir(binary.parent().unwrap()).unwrap();
        mkdir(&contents.join("Resources")).unwrap();
        write(&binary, b"original binary").unwrap();
        write(&contents.join("Resources/package.json"), b"{}").unwrap();
        write(&runtime.join("symbols"), b"not needed for execution").unwrap();
        let index = storage::inventory(&runtime, 4096).unwrap();
        write_json(&runtime.join("FILES.json"), &index).unwrap();
        let bundle = root.join("instructions");
        let files = instructions::default_files();
        let manifest = instructions::manifest("fixture", &files);
        for (name, bytes) in files {
            let path = bundle.join(name);
            mkdir(path.parent().unwrap()).unwrap();
            write(&path, &bytes).unwrap();
        }
        write_json(&bundle.join("manifest.json"), &manifest).unwrap();

        // Exercise only copying and identity checks. This fixture is unsigned.
        let snapshot = Probe::copy_inputs(&runtime, &bundle, &manifest).unwrap();
        let private = snapshot.private.clone();
        assert_eq!(
            fs::metadata(&private).unwrap().permissions().mode() & 0o077,
            0
        );
        assert!(!private.join("symbols").exists());
        assert_eq!(fs::read_dir(private.join("home")).unwrap().count(), 0);
        write(&binary, b"other binary").unwrap();
        assert!(Probe::copy_inputs(&runtime, &bundle, &manifest).is_err());
        write(&binary, b"original binary").unwrap();
        write(&bundle.join("initialize.txt"), b"other instructions").unwrap();
        assert!(Probe::copy_inputs(&runtime, &bundle, &manifest).is_err());
        fs::rename(&root, base.join("moved")).unwrap();
        mkdir(binary.parent().unwrap()).unwrap();
        write(&binary, b"replacement binary").unwrap();
        mkdir(&bundle).unwrap();
        write(&bundle.join("initialize.txt"), b"replacement instructions").unwrap();
        assert_eq!(fs::read(&snapshot.binary).unwrap(), b"original binary");
        assert_eq!(
            instructions::Instructions::load(&snapshot.bundle)
                .unwrap()
                .manifest,
            manifest
        );
        drop(snapshot);
        assert!(!private.exists());
    }
}
