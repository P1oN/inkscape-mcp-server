//! Typed bounded export batches, with complete validation and projection before rendering.
use crate::{
    arguments,
    document::{ParsedSvg, Registry},
    engine_input, inspect, render,
};
use serde_json::{Value, json};
use std::{collections::HashSet, path::PathBuf};

pub fn call(registry: &Registry, args: &Value) -> Result<Value, String> {
    let id = args["doc_id"].as_str().ok_or("doc_id must be a string")?;
    let specs = args["specs"].as_array().ok_or("specs must be a list")?;
    if specs.is_empty() {
        return Err("export batch requires at least one spec".into());
    }
    if specs.len() > 32 {
        return Err("export batch exceeds the item cap (32)".into());
    }
    let mut typed = Vec::new();
    for spec in specs {
        if !spec.is_object() {
            return Err("export spec must be an object".into());
        }
        let format = arguments::string(spec, "format")?
            .ok_or("format must be a string")?
            .trim()
            .to_lowercase();
        typed.push((
            format,
            render::integer(spec, "width_px")?,
            arguments::string(spec, "object_id")?,
        ));
    }
    let dry_run = arguments::boolean(args, "dry_run", true)?;
    let configured = std::env::var("INKSCAPE_MCP_ARTIFACT_MAX_BYTES_PER_DOC")
        .ok()
        .and_then(|s| s.trim().parse::<i64>().ok())
        .filter(|n| *n >= 0)
        .unwrap_or(512 * 1024 * 1024);
    let budget = render::integer(args, "byte_budget")?.unwrap_or(configured);
    if budget <= 0 {
        return Err("byte budget must be a positive integer".into());
    }
    let budget = budget.min(configured) as u64;
    let out = arguments::string(args, "out_dir")?;
    let prefix = arguments::string(args, "name_prefix")?;
    let entry = registry.entries.get(id).ok_or("document id not found")?;
    if let Some(out) = out {
        let path = PathBuf::from(out);
        let directory = if path.is_absolute() {
            path
        } else {
            registry.workspace.roots[entry.root].join(path)
        };
        // Even an explicit output directory is only created at publication.
        let (root, probe) = registry
            .workspace
            .check_output(
                directory
                    .join(".export-batch-probe")
                    .to_str()
                    .ok_or("path rejected: invalid characters")?,
                None,
            )
            .map_err(|error| {
                if error.starts_with("path rejected: outside workspace") {
                    "path rejected: outside workspace".to_owned()
                } else {
                    error
                }
            })?;
        registry.workspace.check_artifact_path(root, &probe)?;
    }
    let lock = if dry_run {
        None
    } else {
        let lock = entry.lock(&registry.workspace)?;
        crate::recovery::recover_document(registry, &lock)?;
        Some(lock)
    };
    let working = registry.working_bytes(id)?;
    let svg = ParsedSvg::parse(&working, registry.workspace.max_input)?;
    let summary = svg.summary(id);
    let ids = if typed.iter().any(|s| s.2.is_some()) {
        inspect::object_nodes(&svg.nodes)
            .filter_map(|node| node.get_property_no_ns("id"))
            .collect::<HashSet<_>>()
    } else {
        HashSet::new()
    };
    drop(svg);
    let mut items = Vec::new();
    let mut projected_total = 0u64;
    for (index, (format, width, object)) in typed.iter().enumerate() {
        if !["png", "pdf", "svg"].contains(&format.as_str()) {
            return Err(format!(
                "spec {index}: unsupported format (expected one of: png, pdf, svg); call list_capabilities to see the supported export formats"
            ));
        }
        if let Some(w) = width {
            if *w <= 0 {
                return Err(format!("spec {index}: width_px must be a positive integer"));
            }
            if *w > i64::from(render::cap()) {
                return Err(format!(
                    "spec {index}: width_px exceeds the configured pixel cap"
                ));
            }
        }
        if let Some(object) = object {
            if !render::safe_object_id(object) {
                return Err(format!("spec {index}: object id is not valid"));
            }
            if !ids.contains(*object) {
                return Err(format!("spec {index}: object id not found in document"));
            }
        }
        let projected = if format == "png" {
            let (w, h) = render::estimated_dimensions(&summary, *width);
            (w as u64)
                .checked_mul(h as u64)
                .and_then(|n| n.checked_mul(4))
                .ok_or("export projection exceeds the supported range")?
        } else {
            working.len().max(4096) as u64
        };
        projected_total = projected_total
            .checked_add(projected)
            .ok_or("export projection exceeds the supported range")?;
        items.push(json!({"index":index,"format":format,"width_px":width,"object_id":object,"projected_bytes":projected,"artifact_path":null,"artifact":null,"workspace_relative_path":null,"status":"planned"}));
    }
    let within = projected_total <= budget;
    if !dry_run && !within {
        return Err(format!(
            "export batch projected output exceeds the byte budget ({projected_total} > {budget} bytes)"
        ));
    }
    let actual_total = if let Some(lock) = lock {
        // Render the same SVG and staged dependencies for every member.
        let input = engine_input::prepare(
            &registry.workspace,
            entry.root,
            entry.source.origin(),
            &working,
        )?;
        let mut pending = render::PendingArtifacts::new(budget);
        for item in &mut items {
            let export_args = json!({"doc_id":id,"format":item["format"],"width_px":item["width_px"],"object_id":item["object_id"],"out_dir":out,"name_prefix":prefix,"inline":false});
            let result = pending.export(registry, &export_args, &input, &summary)?;
            let output = &result["structuredContent"];
            for key in ["artifact_path", "artifact", "workspace_relative_path"] {
                item[key] = output[key].clone();
            }
            item["status"] = json!("exported");
        }
        lock.verify(&registry.workspace)?;
        if registry.working_bytes(id)? != working {
            return Err("working document changed during export".into());
        }
        Some(pending.publish(&registry.workspace)?)
    } else {
        None
    };
    Ok(
        json!({"doc_id":id,"dry_run":dry_run,"item_count":items.len(),"byte_budget":budget,"projected_total_bytes":projected_total,"actual_total_bytes":actual_total,"within_budget":within,"items":items}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::Workspace;

    #[test]
    fn planning_checks_object_ids_and_output_paths_without_creating_directories() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        let mut registry = Registry {
            workspace: Workspace {
                roots: vec![root.clone()],
                max_input: 4096,
                max_output: 65536,
            },
            entries: indexmap::IndexMap::new(),
        };
        std::fs::write(
            root.join("in.svg"),
            b"<svg viewBox='0 0 1 2'><defs id='d'/><rect id='r'/></svg>",
        )
        .unwrap();
        let document = registry.open(&json!({"path":"in.svg"})).unwrap();
        let mut args = json!({"doc_id":document["doc_id"], "out_dir":"missing/sub", "specs":[
            {"format":"png","width_px":1,"object_id":"r"}]});
        let result = call(&registry, &args).unwrap();
        assert!(result["actual_total_bytes"].is_null());
        assert_eq!(result["projected_total_bytes"], 8);
        assert_eq!(result["items"][0]["status"], "planned");
        args["specs"][0]["object_id"] = json!("d");
        assert!(
            call(&registry, &args)
                .unwrap_err()
                .contains("object id not found")
        );
        args["specs"][0]["object_id"] = json!("r");
        args["dry_run"] = json!(false);
        args["byte_budget"] = json!(7);
        assert!(
            call(&registry, &args)
                .unwrap_err()
                .contains("projected output")
        );
        assert!(!root.join("missing").exists());
        args["dry_run"] = json!(true);
        for directory in ["../outside", "broken/sub", "in.svg/sub"] {
            args["out_dir"] = json!(directory);
            if directory == "broken/sub" {
                std::os::unix::fs::symlink(root.join("missing"), root.join("broken")).unwrap();
            }
            assert!(call(&registry, &args).is_err(), "{directory}");
        }
    }
}
