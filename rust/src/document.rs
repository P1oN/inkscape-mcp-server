//! Registry and summary inspection over descriptor-anchored working copies.

use crate::{workspace::Workspace, xml};
use libxml::tree::{Document, Node};
use serde_json::{Value, json};
use std::os::{fd::AsRawFd, unix::fs::MetadataExt};
use std::path::{Path, PathBuf};

pub const INKSCAPE_NS: &str = "http://www.inkscape.org/namespaces/inkscape";
const SODIPODI_NS: &str = "http://sodipodi.sourceforge.net/DTD/sodipodi-0.0.dtd";
const PERSIST_HINT: &str = "Edits apply to a working copy — your original file on disk is NEVER changed. To persist the result, call save_document_as (writes a NEW .svg) or export_document (PNG/PDF/SVG). render_preview only displays it.";

#[cfg(test)]
thread_local! {
    static BEFORE_REGISTRY_TEST: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    static BEFORE_RELOAD_WORKING_TEST: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    static AFTER_PARSE_TEST: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
}

#[derive(Clone)]
pub(crate) enum DocumentSource {
    Created,
    WorkspaceFile(PathBuf),
    LiveCapture(PathBuf),
    // Startup recovery only knows a directory ID, never a reloadable source.
    Unregistered,
}

impl DocumentSource {
    pub(crate) fn path(&self) -> Option<&Path> {
        match self {
            Self::WorkspaceFile(path) | Self::LiveCapture(path) => Some(path),
            Self::Created | Self::Unregistered => None,
        }
    }

    // Generated documents still resolve resources relative to the workspace
    // root and keep the traditional default export basename and registry label.
    pub(crate) fn origin(&self) -> &Path {
        self.path().unwrap_or_else(|| Path::new("document.svg"))
    }
}

#[derive(Clone)]
pub struct Entry {
    pub id: String,
    pub root: usize,
    pub(crate) source: DocumentSource,
    pub opened_at: String,
}

/// An active writer and startup maintenance must never recover the same document.
/// Lock the existing directory, since publishing a working SVG replaces its inode.
#[must_use]
pub(crate) struct DocumentLock<'a> {
    pub(crate) entry: &'a Entry,
    directory: std::fs::File,
}

impl Drop for DocumentLock<'_> {
    fn drop(&mut self) {
        // SAFETY: release our own open descriptor, even during a concurrent fork.
        unsafe { libc::flock(self.directory.as_raw_fd(), libc::LOCK_UN) };
    }
}

impl DocumentLock<'_> {
    // A rename does not move the advisory lock to a new directory at this path.
    // Leave the journal with the original directory if its name has been reused.
    pub(crate) fn verify(&self, workspace: &Workspace) -> Result<(), String> {
        let current = workspace
            .directory_file(self.entry.root, &self.entry.directory())
            .map_err(|_| "document directory changed or is unavailable")?;
        verify_directory(&self.directory, &current)
    }
}

pub(crate) fn verify_directory(
    expected: &std::fs::File,
    current: &std::fs::File,
) -> Result<(), String> {
    let identity = |file: &std::fs::File| {
        file.metadata()
            .map(|m| (m.dev(), m.ino()))
            .map_err(|_| "document lock unavailable")
    };
    if identity(expected)? != identity(current)? {
        return Err("document directory changed while locked".into());
    }
    Ok(())
}

impl Entry {
    pub(crate) fn new(root: usize, source: DocumentSource) -> Self {
        Self {
            id: format!("d_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]),
            root,
            source,
            opened_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Micros, false),
        }
    }

    pub(crate) fn try_lock(
        &self,
        workspace: &Workspace,
    ) -> Result<Option<DocumentLock<'_>>, String> {
        let directory = workspace.directory_file(self.root, &self.directory())?;
        // SAFETY: a live, no-follow document directory descriptor owned by this guard.
        if unsafe { libc::flock(directory.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return match std::io::Error::last_os_error().kind() {
                std::io::ErrorKind::WouldBlock => Ok(None),
                _ => Err("document lock unavailable".into()),
            };
        }
        let lock = DocumentLock {
            entry: self,
            directory,
        };
        lock.verify(workspace)?;
        Ok(Some(lock))
    }

    pub(crate) fn lock(&self, workspace: &Workspace) -> Result<DocumentLock<'_>, String> {
        self.try_lock(workspace)?
            .ok_or_else(|| "document is busy; retry".into())
    }

    pub fn directory(&self) -> PathBuf {
        Path::new(".inkscape-mcp/documents").join(&self.id)
    }

    pub fn working(&self) -> PathBuf {
        self.directory().join("working/document.svg")
    }
}

#[derive(Clone)]
pub struct Registry {
    pub workspace: Workspace,
    pub entries: indexmap::IndexMap<String, Entry>,
}

impl Registry {
    pub fn new() -> Self {
        Self {
            workspace: Workspace::from_env(),
            entries: indexmap::IndexMap::new(),
        }
    }

    pub fn open(&mut self, arguments: &Value) -> Result<Value, String> {
        let path = arguments["path"].as_str().ok_or("path must be a string")?;
        let (root, relative) = self
            .workspace
            .resolve_input(path, crate::arguments::string(arguments, "root_id")?)?;
        let bytes = self
            .workspace
            .read(root, &relative, self.workspace.max_input)?;
        self.seed(
            root,
            DocumentSource::WorkspaceFile(relative),
            bytes,
            "open_document",
        )
    }

    pub fn create(&mut self, arguments: &Value) -> Result<Value, String> {
        let width = crate::arguments::number(&arguments["width"])
            .ok_or("width must be a finite number greater than 0")?;
        let height = crate::arguments::number(&arguments["height"])
            .ok_or("height must be a finite number greater than 0")?;
        if !width.is_finite() || width <= 0.0 {
            return Err("width must be a finite number greater than 0".into());
        }
        if !height.is_finite() || height <= 0.0 {
            return Err("height must be a finite number greater than 0".into());
        }
        let width = crate::style::format_num(width)?;
        let height = crate::style::format_num(height)?;
        let viewbox = if let Some(value) = crate::arguments::string(arguments, "viewBox")? {
            let numbers: Result<Vec<f64>, _> = value
                .split(|c: char| c == ',' || c.is_whitespace())
                .filter(|s| !s.is_empty())
                .map(str::parse)
                .collect();
            let numbers = numbers
                .ok()
                .filter(|v| v.len() == 4 && v.iter().all(|n| n.is_finite()))
                .ok_or("viewBox must be four numbers: 'minx miny width height'")?;
            if numbers[2] <= 0.0 || numbers[3] <= 0.0 {
                return Err("viewBox width/height must be positive".into());
            }
            numbers
                .into_iter()
                .map(crate::style::format_num)
                .collect::<Result<Vec<_>, _>>()?
                .join(" ")
        } else {
            format!("0 0 {width} {height}")
        };
        let background = if let Some(value) = crate::arguments::string(arguments, "background")? {
            format!(
                "<rect id=\"background\" x=\"0\" y=\"0\" width=\"100%\" height=\"100%\" fill=\"{}\"/>",
                crate::style::color(value)?
            )
        } else {
            String::new()
        };
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" viewBox=\"{viewbox}\">{background}</svg>"
        );
        let document = xml::parse(svg.as_bytes(), self.workspace.max_input)?;
        if self.workspace.roots.is_empty() {
            return Err("no workspace root configured".into());
        }
        self.seed(
            0,
            DocumentSource::Created,
            xml::serialize(&document),
            "create_document",
        )
    }

    fn seed(
        &mut self,
        root: usize,
        source: DocumentSource,
        bytes: Vec<u8>,
        tool: &str,
    ) -> Result<Value, String> {
        // Validate before creating directories, copies or the registry entry.
        // A refused open must not leave an unusable managed document behind.
        let mut result_summary = ParsedSvg::parse(&bytes, self.workspace.max_input)
            .map_err(|message| format!("Error calling tool '{tool}': {message}"))?
            .summary("");
        let entry = Entry::new(root, source);
        self.seed_entry(&entry, &bytes)?;
        let id = entry.id;
        result_summary["doc_id"] = json!(id);
        Ok(json!({"doc_id":id,"summary":result_summary,"persist_hint":PERSIST_HINT}))
    }

    /// Register immutable baseline/working bytes without requiring an inspection.
    /// Live sync mirrors the reference registry, including raw snapshots inspected later.
    pub(crate) fn seed_entry(&mut self, entry: &Entry, bytes: &[u8]) -> Result<(), String> {
        let root = entry.root;
        // Reject an unreadable/nonregular registry before creating document files.
        let index = Path::new(".inkscape-mcp/registry.json");
        let previous_index = match self.workspace.file_kind(root, Path::new(".inkscape-mcp"))? {
            None => None,
            Some(_) => self
                .workspace
                .read_optional(root, index, self.workspace.max_output)?,
        };
        self.workspace
            .write_new(root, &entry.directory().join("original.svg"), bytes)?;
        self.workspace.write_new(root, &entry.working(), bytes)?;
        for directory in [
            "snapshots",
            "operations",
            "artifacts/exports",
            "artifacts/preview",
        ] {
            self.workspace
                .ensure_directory(root, &entry.directory().join(directory))?;
        }
        let entries: Vec<_> = self
            .entries
            .values()
            .filter(|e| e.root == root)
            .chain(std::iter::once(entry))
            .map(|e| {
                json!({
                    "doc_id":e.id,"source_path":e.source.origin().to_string_lossy(),
                    "workspace_dir_name":e.id,"opened_at":e.opened_at
                })
            })
            .collect();
        #[cfg(test)]
        BEFORE_REGISTRY_TEST.with(|hook| {
            if let Some(action) = hook.borrow_mut().take() {
                action();
            }
        });
        if let Err(error) = self.workspace.atomic_write(
            root,
            index,
            &serde_json::to_vec_pretty(&json!({"documents":entries})).unwrap(),
        ) {
            // A post-rename fsync failure can still have published the candidate.
            let rollback = match previous_index {
                Some(bytes) => self.workspace.atomic_write(root, index, &bytes),
                None => self
                    .workspace
                    .read_optional(root, index, self.workspace.max_output)
                    .and_then(|current| {
                        if current.is_some() {
                            self.workspace.remove_file(root, index)
                        } else {
                            Ok(())
                        }
                    }),
            };
            if rollback.is_err() {
                return Err("document registration failed; registry recovery required, candidate bytes retained".into());
            }
            // Candidate files remain available for diagnosis; never expose a failed
            // registration as an active in-memory document.
            return Err(error);
        }
        self.entries.insert(entry.id.clone(), entry.clone());
        Ok(())
    }

    pub(crate) fn working_bytes(&self, id: &str) -> Result<Vec<u8>, String> {
        let entry = self.entries.get(id).ok_or("document id not found")?;
        self.workspace
            .read(entry.root, &entry.working(), self.workspace.max_input)
    }

    pub(crate) fn parsed(&self, id: &str) -> Result<ParsedSvg, String> {
        ParsedSvg::parse(&self.working_bytes(id)?, self.workspace.max_input)
    }

    pub fn summary(&self, id: &str) -> Result<Value, String> {
        Ok(self.parsed(id)?.summary(id))
    }

    pub fn reload(&self, arguments: &Value) -> Result<Value, String> {
        let id = arguments["doc_id"]
            .as_str()
            .ok_or("doc_id must be a string")?;
        let entry = self.entries.get(id).ok_or("document id not found")?;
        // Reference ordering: even a refused reload keeps its pre-reload checkpoint.
        let lock = entry.lock(&self.workspace)?;
        crate::recovery::recover_document(self, &lock)?;
        let checkpoint =
            crate::transaction::snapshot_locked(self, &lock, Some("pre-reload"), None)?;
        let original = entry.directory().join("original.svg");
        let previous_original =
            self.workspace
                .read(entry.root, &original, self.workspace.max_input)?;
        let previous_working =
            self.workspace
                .read(entry.root, &entry.working(), self.workspace.max_input)?;
        // Reopen the registered relative path under the original root through
        // the descriptor walk. A replaced symlink must never redirect reload.
        let replacement = match &entry.source {
            DocumentSource::Created => None,
            DocumentSource::WorkspaceFile(path) | DocumentSource::LiveCapture(path) => Some(
                self.workspace
                    .read(entry.root, path, self.workspace.max_input)?,
            ),
            DocumentSource::Unregistered => return Err("document id not found".into()),
        };
        let bytes = replacement.as_deref().unwrap_or(&previous_original);
        // Refuse malformed replacement before overwriting either managed copy.
        let result_summary = ParsedSvg::parse(bytes, self.workspace.max_input)?.summary(id);
        // The directory name may have been reused while parsing or syncing.
        // Check ownership before staging and again just before each rename.
        let write_locked = |path: &Path, data: &[u8]| {
            lock.verify(&self.workspace)?;
            self.workspace
                .atomic_write_checked(entry.root, path, data, || lock.verify(&self.workspace))
                .map_err(crate::workspace::PublishError::message)
        };
        let write = (|| {
            if replacement.is_some() {
                write_locked(&original, bytes)?;
            }
            #[cfg(test)]
            BEFORE_RELOAD_WORKING_TEST.with(|hook| {
                if let Some(action) = hook.borrow_mut().take() {
                    action();
                }
            });
            write_locked(&entry.working(), bytes)
        })();
        lock.verify(&self.workspace)?;
        if let Err(error) = write {
            // fsync errors can occur after rename; restore both prior byte streams.
            let restore = |path: &Path, previous: &[u8]| {
                if self
                    .workspace
                    .read(entry.root, path, self.workspace.max_input)
                    .is_ok_and(|current| current == previous)
                {
                    Ok(())
                } else {
                    write_locked(path, previous)
                }
            };
            let baseline = restore(&original, &previous_original);
            let working = restore(&entry.working(), &previous_working);
            if baseline.is_err() || working.is_err() {
                return Err(format!(
                    "{error}; reload rollback failed; pre-reload snapshot retained"
                ));
            }
            return Err(error);
        }
        Ok(
            json!({"doc_id":id,"pre_reload_snapshot_id":checkpoint["snapshot_id"],"summary":result_summary}),
        )
    }
}

pub fn elements(root: Node) -> Vec<Node> {
    inkscape_mcp_rust::helper_svg::elements(root)
}

/// A single read-only parse for a report. Keep the document alive for its node
/// handles and never retain either across requests or DOM mutations.
pub(crate) struct ParsedSvg {
    pub(crate) nodes: Vec<Node>,
    pub(crate) document: Document,
}

impl ParsedSvg {
    pub(crate) fn parse(bytes: &[u8], limit: usize) -> Result<Self, String> {
        let document = xml::parse(bytes, limit)?;
        let root = document
            .get_root_element()
            .ok_or("document could not be parsed safely")?;
        #[cfg(test)]
        AFTER_PARSE_TEST.with(|hook| {
            if let Some(action) = hook.borrow_mut().take() {
                action();
            }
        });
        Ok(Self {
            nodes: elements(root),
            document,
        })
    }

    pub(crate) fn root(&self) -> &Node {
        &self.nodes[0]
    }

    pub(crate) fn viewbox(&self) -> Option<[f64; 4]> {
        let raw = self.root().get_property_no_ns("viewBox")?;
        let mut parts = raw
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|s| !s.is_empty());
        let mut values = [0.0; 4];
        for value in &mut values {
            *value = parts
                .next()?
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())?;
        }
        parts.next().is_none().then_some(values)
    }

    pub(crate) fn summary(&self, id: &str) -> Value {
        let root = self.root();
        let nodes = &self.nodes;
        let width = root.get_property_no_ns("width");
        let units = root
            .get_property_ns("document-units", INKSCAPE_NS)
            .or_else(|| root.get_property_ns("document-units", SODIPODI_NS))
            .or_else(|| {
                width.as_ref().and_then(|value| {
                    let trimmed = value.trim();
                    let suffix: String = trimmed
                        .chars()
                        .rev()
                        .take_while(|c| c.is_ascii_lowercase() || *c == '%')
                        .collect::<String>()
                        .chars()
                        .rev()
                        .collect();
                    (!suffix.is_empty()).then_some(suffix)
                })
            });
        let viewbox = self.viewbox();
        let page_count = nodes
            .iter()
            .filter(|n| {
                n.get_name() == "page"
                    && n.get_namespace()
                        .is_some_and(|ns| ns.get_href() == INKSCAPE_NS)
            })
            .count()
            .max(1);
        let num_objects = crate::inspect::object_nodes(nodes).count();
        let num_layers = nodes
            .iter()
            .filter(|n| {
                n.get_name() == "g"
                    && n.get_property_ns("groupmode", INKSCAPE_NS).as_deref() == Some("layer")
            })
            .count();
        json!({"doc_id":id,"width":width,"height":root.get_property_no_ns("height"),"units":units,
        "viewbox":viewbox,"page_count":page_count,"num_objects":num_objects,
        "num_layers":num_layers,"root_tag":root.get_name()})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn fixture() -> (tempfile::TempDir, Registry) {
        let dir = tempfile::tempdir().unwrap();
        let registry = Registry {
            workspace: Workspace {
                roots: vec![dir.path().canonicalize().unwrap()],
                max_input: 4096,
                max_output: 4096,
            },
            entries: indexmap::IndexMap::new(),
        };
        (dir, registry)
    }

    #[test]
    fn each_report_uses_one_working_copy_even_if_replaced_after_parse() {
        let (dir, mut registry) = fixture();
        let before = b"<svg viewBox='0 0 20 20'><rect id='r' fill='red'/></svg>";
        let after =
            b"<svg viewBox='0 0 -1 20'><image id='i' href='new.png'/><circle id='i'/></svg>";
        fs::write(dir.path().join("source.svg"), before).unwrap();
        let opened = registry.open(&json!({"path":"source.svg"})).unwrap();
        let id = opened["doc_id"].as_str().unwrap();
        let working = dir.path().join(registry.entries[id].working());
        let inspect = || crate::inspect::document(&registry, id);
        let validate = || crate::validate::document(&registry, id);
        let quality = || crate::quality::apply(&registry, "quality_report", &opened);
        let mut inconsistent = Vec::new();
        for (name, report) in [
            ("inspect", &inspect as &dyn Fn() -> Result<Value, String>),
            ("validate", &validate),
            ("quality", &quality),
        ] {
            fs::write(&working, before).unwrap();
            let expected = report().unwrap();
            let path = working.clone();
            AFTER_PARSE_TEST.with(|hook| {
                *hook.borrow_mut() = Some(Box::new(move || fs::write(path, after).unwrap()));
            });
            if report().unwrap() != expected {
                inconsistent.push(name);
            }
            assert_eq!(fs::read(&working).unwrap(), after);
            assert_ne!(report().unwrap(), expected);
        }
        assert!(inconsistent.is_empty(), "mixed versions: {inconsistent:?}");
    }

    #[test]
    fn inspection_matches_resources_and_preserves_first_use_order() {
        let (dir, mut registry) = fixture();
        fs::write(
            dir.path().join("source.svg"),
            br##"<svg viewBox="0 0 20 20">
                <rect id="r" style="fill:#fed;stroke:#abc"/>
                <image id="i" href="example.png" fill="#ffeedd"/>
                <text id="t" fill="red" font-family="serif">hello</text>
            </svg>"##,
        )
        .unwrap();
        let opened = registry.open(&json!({"path":"source.svg"})).unwrap();
        let id = opened["doc_id"].as_str().unwrap();
        let report = crate::inspect::document(&registry, id).unwrap();
        assert_eq!(report["summary"], opened["summary"]);
        for leaf in ["tree", "layers", "styles", "fonts", "assets"] {
            assert_eq!(
                report[leaf],
                crate::inspect::resource(&registry, id, leaf).unwrap()
            );
        }
        assert_eq!(
            report["styles"]["colors"],
            json!(["#ffeedd", "#aabbcc", "red"])
        );
        assert_eq!(report["assets"]["assets"][0]["used_by"], "i");
        assert_eq!(report["fonts"]["fonts"][0]["used_by"], "t");
        assert_eq!(report["objects"][2]["text"], "hello");
    }

    #[test]
    fn non_finite_viewbox_is_a_validation_error() {
        let (dir, mut registry) = fixture();
        for raw in ["0 0 1e999 20", "0 0 10 NaN", "-inf 0 10 20"] {
            fs::write(
                dir.path().join("bad.svg"),
                format!("<svg viewBox='{raw}'/>"),
            )
            .unwrap();
            let opened = registry.open(&json!({"path":"bad.svg"})).unwrap();
            let report =
                crate::validate::document(&registry, opened["doc_id"].as_str().unwrap()).unwrap();
            assert_eq!(report["findings"][0]["code"], "viewbox_invalid");
            assert_eq!(report["findings"][0]["locator"], raw);
        }
    }

    #[test]
    fn reload_distinguishes_created_seed_and_real_document_svg() {
        let (dir, mut registry) = fixture();
        let source = dir.path().join("document.svg");
        fs::write(&source, b"<svg/>").unwrap();
        let created = registry.create(&json!({"width":10,"height":20})).unwrap();
        let opened = registry.open(&json!({"path":"document.svg"})).unwrap();
        let seed = &registry.entries[created["doc_id"].as_str().unwrap()];
        let path = dir.path().join(seed.working());
        let baseline = fs::read(&path).unwrap();
        fs::write(&path, b"<svg><rect/></svg>").unwrap();
        let replacement = b"<svg><circle/></svg>";
        fs::write(&source, replacement).unwrap();
        registry.reload(&created).unwrap();
        assert_eq!(fs::read(path).unwrap(), baseline);
        let refreshed = registry.reload(&opened).unwrap();
        let entry = &registry.entries[opened["doc_id"].as_str().unwrap()];
        assert_eq!(refreshed["summary"]["num_objects"], 1);
        assert_eq!(
            fs::read(dir.path().join(entry.working())).unwrap(),
            replacement
        );
        assert_eq!(fs::read(&source).unwrap(), replacement);
    }

    #[test]
    fn reload_does_not_publish_or_roll_back_into_a_replaced_directory() {
        let (dir, mut registry) = fixture();
        let source = dir.path().join("source.svg");
        fs::write(&source, b"<svg/>").unwrap();
        let opened = registry.open(&json!({"path":"source.svg"})).unwrap();
        let entry = &registry.entries[opened["doc_id"].as_str().unwrap()];
        let directory = dir.path().join(entry.directory());
        let moved = dir.path().join("moved");
        let working = dir.path().join(entry.working());
        let original = directory.join("original.svg");
        fs::write(&source, b"<svg><rect/></svg>").unwrap();
        BEFORE_RELOAD_WORKING_TEST.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                fs::rename(&directory, moved).unwrap();
                fs::create_dir_all(directory.join("working")).unwrap();
                fs::write(directory.join("original.svg"), b"other baseline").unwrap();
                fs::write(directory.join("working/document.svg"), b"other working").unwrap();
            }));
        });
        let error = registry.reload(&opened).unwrap_err();
        assert!(error.contains("document directory changed"), "{error}");
        assert_eq!(fs::read(original).unwrap(), b"other baseline");
        assert_eq!(fs::read(working).unwrap(), b"other working");
    }

    #[test]
    fn save_reserves_only_real_document_sources() {
        let (dir, mut registry) = fixture();
        let created = registry.create(&json!({"width":10,"height":20})).unwrap();
        let args = json!({"doc_id":created["doc_id"],"dest_path":"document.svg"});
        crate::save::document(&registry, &args).unwrap();
        let path = dir.path().join("document.svg");
        let saved = fs::read(&path).unwrap();
        registry.open(&json!({"path":"document.svg"})).unwrap();
        let approved = json!({"doc_id":created["doc_id"],"dest_path":"document.svg",
            "overwrite":true,"approval_token":"approved"});
        assert_eq!(
            crate::save::document(&registry, &approved).unwrap_err(),
            "cannot overwrite a managed document file"
        );
        assert_eq!(fs::read(path).unwrap(), saved);
    }

    #[test]
    fn reload_refuses_lost_or_replaced_sources_and_keeps_pre_reload_checkpoint() {
        let (dir, mut registry) = fixture();
        let source = dir.path().join("fixture.svg");
        let other = dir.path().join("replacement.svg");
        let original = b"<svg/>";
        let edited = b"<svg><rect/></svg>";
        fs::write(&source, original).unwrap();
        let opened = registry.open(&json!({"path":"fixture.svg"})).unwrap();
        let entry = &registry.entries[opened["doc_id"].as_str().unwrap()];
        let working = dir.path().join(entry.working());
        fs::write(&working, edited).unwrap();
        fs::rename(&source, &other).unwrap();
        let check_refusal = |count: usize| {
            assert!(
                registry
                    .reload(&opened)
                    .unwrap_err()
                    .starts_with("path rejected")
            );
            assert_eq!(fs::read(&working).unwrap(), edited);
            assert_eq!(
                fs::read(dir.path().join(entry.directory()).join("original.svg")).unwrap(),
                original
            );
            let checkpoints = crate::transaction::list_snapshots(&registry, entry).unwrap();
            assert_eq!(checkpoints.len(), count);
            let last = checkpoints.last().unwrap();
            assert_eq!(last["label"], "pre-reload");
            let checkpoint = dir
                .path()
                .join(entry.directory())
                .join("snapshots")
                .join(last["file"].as_str().unwrap());
            assert_eq!(fs::read(checkpoint).unwrap(), edited);
        };
        check_refusal(1);
        std::os::unix::fs::symlink(&other, &source).unwrap();
        check_refusal(2);
        fs::remove_file(&source).unwrap();
        fs::create_dir(&source).unwrap();
        check_refusal(3);
    }

    #[test]
    fn failed_registry_destination_does_not_publish_a_document_or_copy() {
        let (_dir, mut registry) = fixture();
        let root = registry.workspace.roots[0].clone();
        std::fs::create_dir_all(root.join(".inkscape-mcp/registry.json")).unwrap();
        std::fs::write(root.join("fixture.svg"), "<svg><rect id=\"r\"/></svg>").unwrap();
        assert!(registry.open(&json!({"path":"fixture.svg"})).is_err());
        assert!(registry.entries.is_empty());
        assert!(!root.join(".inkscape-mcp/documents").exists());
        assert!(root.join(".inkscape-mcp/registry.json").is_dir());
        std::fs::remove_dir(root.join(".inkscape-mcp/registry.json")).unwrap();
        assert!(registry.open(&json!({"path":"fixture.svg"})).is_ok());
        assert_eq!(registry.entries.len(), 1);
    }

    #[test]
    fn late_registry_write_failure_does_not_publish_candidate_in_memory() {
        let (_dir, mut registry) = fixture();
        let root = registry.workspace.roots[0].clone();
        let original = b"<svg><rect id=\"r\"/></svg>";
        std::fs::write(root.join("fixture.svg"), original).unwrap();
        let destination = root.join(".inkscape-mcp/registry.json");
        BEFORE_REGISTRY_TEST.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || std::fs::create_dir(destination).unwrap()))
        });
        assert!(registry.open(&json!({"path":"fixture.svg"})).is_err());
        assert!(registry.entries.is_empty());
        assert_eq!(std::fs::read(root.join("fixture.svg")).unwrap(), original);
        // Ambiguous persistence retains candidate bytes for diagnosis, never
        // presents them as a successfully opened document or deletes originals.
        assert_eq!(
            std::fs::read_dir(root.join(".inkscape-mcp/documents"))
                .unwrap()
                .count(),
            1
        );
    }

    #[test]
    fn refused_open_validates_before_any_managed_write_and_valid_open_still_works() {
        let (_dir, mut registry) = fixture();
        let root = registry.workspace.roots[0].clone();
        for bytes in [b"<svg><g></svg>".as_slice(), b"<x:svg/>"] {
            let original = root.join("fixture.svg");
            std::fs::write(&original, bytes).unwrap();
            let modified = std::fs::metadata(&root).unwrap().modified().unwrap();
            let error = registry.open(&json!({"path":"fixture.svg"})).unwrap_err();
            assert_eq!(
                error,
                "Error calling tool 'open_document': document could not be parsed safely"
            );
            assert!(registry.entries.is_empty());
            assert!(!root.join(".inkscape-mcp").exists());
            assert_eq!(std::fs::read(&original).unwrap(), bytes);
            assert_eq!(
                std::fs::metadata(&root).unwrap().modified().unwrap(),
                modified
            );
        }
        let bytes = br#"<svg xmlns="http://www.w3.org/2000/svg"><rect id="r"/></svg>"#;
        std::fs::write(root.join("fixture.svg"), bytes).unwrap();
        let opened = registry.open(&json!({"path":"fixture.svg"})).unwrap();
        let id = opened["doc_id"].as_str().unwrap();
        assert_eq!(opened["summary"]["doc_id"], id);
        assert_eq!(opened["summary"]["num_objects"], 1);
        assert_eq!(registry.summary(id).unwrap(), opened["summary"]);
        assert_eq!(registry.entries.len(), 1);
        assert_eq!(std::fs::read(root.join("fixture.svg")).unwrap(), bytes);
    }
}
