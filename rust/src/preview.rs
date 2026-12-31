//! Operation-linked previews generated in a private staging directory, then securely adopted.

use crate::{document::DocumentLock, process, workspace::Workspace, xml};
use sha2::{Digest, Sha256};
use std::path::Path;

pub(crate) struct PublishedPreview {
    pub path: String,
    pub sha256: String,
}

pub(crate) fn operation_path(operation: &str, phase: &str) -> String {
    format!("artifacts/preview/op-{operation}-{phase}.png")
}

pub fn operation_preview(
    workspace: &Workspace,
    lock: &DocumentLock<'_>,
    operation: &str,
    phase: &str,
    svg: &[u8],
) -> Option<PublishedPreview> {
    match operation_preview_inner(workspace, lock, operation, phase, svg) {
        Ok(path) => Some(path),
        Err(error) => {
            eprintln!(
                "{}",
                serde_json::json!({"event":"operation_preview_failed","error":error})
            );
            None
        }
    }
}

fn operation_preview_inner(
    workspace: &Workspace,
    lock: &DocumentLock<'_>,
    operation: &str,
    phase: &str,
    svg: &[u8],
) -> Result<PublishedPreview, String> {
    let entry = lock.entry;
    let binary = process::inkscape_binary().ok_or("Inkscape is unavailable")?;
    let document = xml::parse(svg, workspace.max_input)?;
    let root = document
        .get_root_element()
        .ok_or("document could not be parsed safely")?;
    ensure_raster_bounds(&root)?;
    // Use the exact transaction bytes, retaining the source's asset base.
    let input_bytes =
        crate::engine_input::prepare(workspace, entry.root, entry.source.origin(), svg)?;
    let temporary = tempfile::Builder::new()
        .prefix("imcp-render-")
        .tempdir()
        .map_err(|_| "render staging unavailable")?;
    let stage = Workspace {
        roots: vec![
            temporary
                .path()
                .canonicalize()
                .map_err(|_| "render staging unavailable")?,
        ],
        max_input: workspace.max_input,
        max_output: workspace.max_output,
    };
    stage.write_new(0, Path::new("input.svg"), &input_bytes.bytes)?;
    let output = stage.roots[0].join("output.png");
    let input = stage.roots[0].join("input.svg");
    let warm = crate::engine::export(
        &workspace.roots[entry.root].join(entry.working()),
        &binary,
        &input,
        &output,
        "png",
        None,
    )
    .is_ok()
        && stage
            .regular_info(0, Path::new("output.png"), false)?
            .is_some();
    if !warm {
        let _ = stage.remove_file(0, Path::new("output.png"));
        let outcome = process::run(
            &binary,
            &[
                "--export-type=png".into(),
                format!("--export-filename={}", output.display()),
                "--export-area-page".into(),
                input.to_string_lossy().into_owned(),
            ],
            process::timeout(),
        )?;
        eprintln!(
            "{}",
            serde_json::json!({"event":"operation_preview_process","duration_s":outcome.duration_s,
            "stdout_bytes":outcome.stdout.len(),"timed_out":outcome.timed_out})
        );
        if outcome.timed_out {
            return Err("render timed out".into());
        }
        if !outcome.success {
            return Err("render failed".into());
        }
    }
    let png = stage.read(0, Path::new("output.png"), workspace.max_output)?;
    if !valid_preview(&png, crate::render::cap()) {
        return Err("render failed".into());
    }
    publish(workspace, lock, operation, phase, &png)
}

// A successful exit and a PNG signature do not guarantee a complete render.
fn valid_preview(bytes: &[u8], cap: u32) -> bool {
    let Ok(mut reader) = png::Decoder::new(std::io::Cursor::new(bytes)).read_info() else {
        return false;
    };
    let info = reader.info();
    if info.width > cap
        || info.height > cap
        || info.animation_control.is_some()
        || reader
            .output_buffer_size()
            .is_none_or(|size| size > 512 * 1024 * 1024)
    {
        return false;
    }
    loop {
        match reader.next_interlaced_row() {
            Ok(Some(_)) => (),
            Ok(None) => return reader.finish().is_ok(),
            Err(_) => return false,
        }
    }
}

fn publish(
    workspace: &Workspace,
    lock: &DocumentLock<'_>,
    operation: &str,
    phase: &str,
    png: &[u8],
) -> Result<PublishedPreview, String> {
    let entry = lock.entry;
    let relative = operation_path(operation, phase);
    lock.verify(workspace)?;
    workspace.write_new(entry.root, &entry.directory().join(&relative), png)?;
    Ok(PublishedPreview {
        path: relative,
        sha256: format!("{:x}", Sha256::digest(png)),
    })
}

fn ensure_raster_bounds(root: &libxml::tree::Node) -> Result<(), String> {
    let cap = f64::from(crate::render::cap());
    let pattern = regex::Regex::new(
        r"^\s*([+-]?(?:[0-9]*\.?[0-9]+)(?:[eE][+-]?[0-9]+)?)\s*(px|pt|pc|mm|cm|in)?\s*$",
    )
    .unwrap();
    let declarations = crate::style::declarations(root)?;
    for property in ["width", "height"] {
        if let Some(value) = declarations
            .get(property)
            .cloned()
            .or_else(|| root.get_property_no_ns(property))
        {
            if value.trim().ends_with('%') {
                continue;
            }
            let capture = pattern
                .captures(&value)
                .ok_or("render dimensions could not be bounded")?;
            let number = capture[1]
                .parse::<f64>()
                .map_err(|_| "render dimensions could not be bounded")?;
            let factor = match capture.get(2).map(|unit| unit.as_str()) {
                Some("pt") => 96.0 / 72.0,
                Some("pc") => 16.0,
                Some("mm") => 96.0 / 25.4,
                Some("cm") => 96.0 / 2.54,
                Some("in") => 96.0,
                _ => 1.0,
            };
            if !number.is_finite() || number * factor > cap {
                return Err("export dimensions exceed the configured pixel limit".into());
            }
        }
    }
    if let Some(viewbox) = root.get_property_no_ns("viewBox") {
        let values: Result<Vec<f64>, _> = viewbox
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|s| !s.is_empty())
            .map(str::parse)
            .collect();
        if let Ok(values) = values
            && values.len() == 4
            && values[2..].iter().any(|v| !v.is_finite() || *v > cap)
        {
            return Err("export dimensions exceed the configured pixel limit".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Entry;

    #[test]
    fn only_complete_bounded_pngs_are_published() {
        let mut bytes = Vec::new();
        png::Encoder::new(&mut bytes, 2, 1)
            .write_header()
            .unwrap()
            .write_image_data(&[0, 1])
            .unwrap();
        assert!(valid_preview(&bytes, 2));
        assert!(!valid_preview(&bytes, 1));
        assert!(!valid_preview(&bytes[..8], 2));
        assert!(!valid_preview(&bytes[..bytes.len() - 12], 2));
        bytes[42] ^= 1;
        assert!(!valid_preview(&bytes, 2));
    }

    #[test]
    fn preview_cannot_recreate_or_write_into_a_replaced_document() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let workspace = Workspace {
            roots: vec![root.clone()],
            max_input: 4096,
            max_output: 4096,
        };
        let entry = Entry::new(
            0,
            crate::document::DocumentSource::WorkspaceFile("source.svg".into()),
        );
        workspace.ensure_directory(0, &entry.directory()).unwrap();
        let lock = entry.lock(&workspace).unwrap();
        let path = root.join(entry.directory());
        std::fs::rename(&path, path.with_extension("moved")).unwrap();
        let attempt = || publish(&workspace, &lock, "op_00000001", "after", b"preview");
        assert!(attempt().is_err());
        assert!(!path.exists());
        std::fs::create_dir(&path).unwrap();
        assert!(attempt().is_err());
        assert_eq!(std::fs::read_dir(path).unwrap().count(), 0);
    }
}
