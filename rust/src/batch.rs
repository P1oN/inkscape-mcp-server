//! Every typed DOM batch member reuses its single-edit kernel in one transaction.

use crate::{
    canvas, create, delete, document::Registry, duplicate, fragment, gradient, group, identity,
    object_index::ObjectIndex, recolor, reparent, repeat, structure, style, text, tile,
    transaction, transform, use_object,
};
use serde_json::{Value, json};

enum Mutation {
    Style(style::Mutation),
    Canvas(canvas::Mutation),
    Identity(identity::Mutation),
    Delete(delete::Mutation),
    Create(create::Mutation),
    Gradient(gradient::Mutation),
    Group(group::Mutation),
    Use(use_object::Mutation),
    Structure(structure::Mutation),
    Reparent(reparent::Mutation),
    Duplicate(duplicate::Mutation),
    Tile(tile::Mutation),
    Text(text::Mutation),
    Transform(transform::Mutation),
    Recolor(recolor::Mutation),
    Repeat(repeat::Mutation),
    Fragment(fragment::Mutation),
}

impl Mutation {
    fn mutate(
        &self,
        document: &mut libxml::tree::Document,
        index: Option<&ObjectIndex>,
        max_bytes: usize,
    ) -> Result<String, String> {
        match self {
            Self::Repeat(m) => m.mutate(document, max_bytes),
            Self::Fragment(m) => m.mutate(document),
            Self::Tile(m) => m.mutate(document, max_bytes),
            Self::Duplicate(m) => m.mutate(document),
            Self::Reparent(m) => m.mutate(document),
            Self::Structure(m) => m.mutate(document),
            Self::Use(m) => m.mutate(document),
            Self::Group(m) => m.mutate(document),
            Self::Gradient(m) => m.mutate(document),
            Self::Create(m) => m.mutate(document),
            Self::Delete(m) => m.mutate(document),
            Self::Identity(m) => m.mutate(document),
            Self::Canvas(m) => m.mutate(document),
            Self::Style(m) => match index {
                Some(index) => m.mutate_indexed(index),
                None => m.mutate(document),
            },
            Self::Text(m) => m.mutate(document),
            Self::Transform(m) => match index {
                Some(index) => m.mutate_indexed(index),
                None => m.mutate(document),
            },
            Self::Recolor(m) => m.mutate(document),
        }
    }
}

pub fn apply(registry: &Registry, arguments: &Value) -> Result<Value, String> {
    apply_named(registry, arguments, "apply_edits", None)
}

pub(crate) fn apply_named(
    registry: &Registry,
    arguments: &Value,
    tool: &str,
    match_count: Option<usize>,
) -> Result<Value, String> {
    let id = arguments["doc_id"]
        .as_str()
        .ok_or("doc_id must be a string")?;
    let edits = arguments["edits"]
        .as_array()
        .ok_or("edits must be a list")?;
    if edits.is_empty() {
        return Err("apply_edits requires at least one edit".into());
    }
    if edits.len() > 64 {
        return Err("apply_edits batch exceeds 64 edits".into());
    }
    let mut mutations = Vec::new();
    let mut operations = Vec::new();
    for edit in edits {
        let operation = edit["op"]
            .as_str()
            .ok_or("batch edit requires an op field")?;
        match operation {
            "create_rect" | "create_circle" | "create_ellipse" | "create_line"
            | "create_polygon" | "create_polyline" | "create_path" | "create_text" => {
                mutations.push(Mutation::Create(create::Mutation::build(operation, edit)?))
            }
            "add_linear_gradient" | "add_radial_gradient" => mutations.push(Mutation::Gradient(
                gradient::Mutation::build(operation, edit)?,
            )),
            "create_group" | "set_group_mode" => {
                mutations.push(Mutation::Group(group::Mutation::build(operation, edit)?))
            }
            "create_use" => mutations.push(Mutation::Use(use_object::Mutation::build(edit)?)),
            "group_objects" => {
                mutations.push(Mutation::Structure(structure::Mutation::build(edit)?))
            }
            "reparent_object" => {
                mutations.push(Mutation::Reparent(reparent::Mutation::build(edit)?))
            }
            "repeat_objects" => mutations.push(Mutation::Repeat(repeat::Mutation::build(edit)?)),
            "replace_svg_fragment" => mutations.push(Mutation::Fragment(
                fragment::Mutation::build(edit, registry.workspace.max_input)?,
            )),
            "tile" => mutations.push(Mutation::Tile(tile::Mutation::build(edit)?)),
            "duplicate_object" => {
                mutations.push(Mutation::Duplicate(duplicate::Mutation::build(edit)?))
            }
            "delete_object" => mutations.push(Mutation::Delete(delete::Mutation::build(edit)?)),
            "rename_object" => mutations.push(Mutation::Identity(identity::Mutation::build(edit)?)),
            "resize_canvas" | "normalize_viewbox" => {
                mutations.push(Mutation::Canvas(canvas::Mutation::build(operation, edit)?))
            }
            "move_object" | "scale_object" | "rotate_object" => mutations.push(
                Mutation::Transform(transform::Mutation::build(operation, edit)?),
            ),
            "replace_text" | "set_font" => {
                mutations.push(Mutation::Text(text::Mutation::build(operation, edit)?))
            }
            "set_fill" | "set_stroke" | "set_opacity" => {
                mutations.push(Mutation::Style(style::Mutation::build(operation, edit)?))
            }
            "replace_color" | "apply_palette" => mutations.push(Mutation::Recolor(
                recolor::Mutation::build(operation, edit)?,
            )),
            _ => {
                return Err(format!(
                    "Rust migration pending: batch member {operation} has not been ported"
                ));
            }
        }
        operations.push(operation.to_string());
    }
    let risk = if operations
        .iter()
        .any(|op| ["delete_object", "replace_svg_fragment"].contains(&op.as_str()))
    {
        "high"
    } else {
        "medium"
    };
    let mut params = json!({"edit_count":edits.len(),"ops":operations});
    if let Some(count) = match_count {
        params["match_count"] = json!(count);
    }
    let mut result = transaction::apply_dom(
        registry,
        id,
        tool,
        params,
        risk,
        crate::arguments::string(arguments, "approval_token")?,
        |document| {
            let mut index = None;
            let mut summaries = Vec::new();
            for (name, mutation) in operations.iter().zip(&mutations) {
                // Only these attribute edits preserve every indexed ID and node.
                // Drop handles before any other kernel can unlink a subtree.
                if mutations.len() > 1
                    && matches!(mutation, Mutation::Style(_) | Mutation::Transform(_))
                {
                    if index.is_none() {
                        index = Some(ObjectIndex::new(document, None)?);
                    }
                } else {
                    index = None;
                }
                summaries.push(format!(
                    "{name}: {}",
                    mutation.mutate(document, index.as_ref(), registry.workspace.max_input)?
                ));
            }
            Ok(format!(
                "applied {} edit(s) | {}",
                mutations.len(),
                summaries.join(" | ")
            ))
        },
    )?;
    result["edit_count"] = json!(edits.len());
    result["risk_class"] = json!(risk);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object_index::BUILDS;

    fn fixture(svg: &[u8]) -> (tempfile::TempDir, Registry, String) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("source.svg"), svg).unwrap();
        let mut registry = Registry {
            workspace: crate::workspace::Workspace {
                roots: vec![dir.path().canonicalize().unwrap()],
                max_input: 100_000,
                max_output: 100_000,
            },
            entries: indexmap::IndexMap::new(),
        };
        let opened = registry.open(&json!({"path":"source.svg"})).unwrap();
        (dir, registry, opened["doc_id"].as_str().unwrap().to_owned())
    }

    #[test]
    fn maximum_style_batch_builds_one_index_per_request_and_no_history_for_noops() {
        let svg = br#"<svg><rect id="r" fill="red"/><rect id="s" fill="red"/></svg>"#;
        let (dir, registry, id) = fixture(svg);
        let edits = vec![json!({"op":"set_fill","object_ids":["r","s"],"color":"red"}); 64];
        let args = json!({"doc_id":id,"edits":edits});
        BUILDS.set(0);
        for count in 1..=2 {
            let result = apply(&registry, &args).unwrap();
            assert_eq!(result["changed"], false);
            assert_eq!(result["edit_count"], 64);
            assert_eq!(BUILDS.get(), count);
        }
        let entry = &registry.entries[&id];
        assert_eq!(
            std::fs::read(dir.path().join(entry.working())).unwrap(),
            svg
        );
        for name in ["operations", "snapshots"] {
            assert_eq!(
                std::fs::read_dir(dir.path().join(entry.directory()).join(name))
                    .unwrap()
                    .count(),
                0
            );
        }
    }

    #[test]
    fn rebuild_after_rename_delete_and_reuse_of_id() {
        let svg =
            br#"<svg xmlns="http://www.w3.org/2000/svg"><rect id="r" width="1" height="1"/></svg>"#;
        let (dir, registry, id) = fixture(svg);
        let args = json!({"doc_id":id,"approval_token":"approved","edits":[
            {"op":"set_fill","object_ids":["r"],"color":"red"},
            {"op":"rename_object","object_id":"r","new_id":"s"},
            {"op":"move_object","object_id":"s","dx":1,"dy":2},
            {"op":"delete_object","object_ids":["s"]},
            {"op":"create_rect","object_id":"s","x":0,"y":0,"width":4,"height":5},
            {"op":"set_fill","object_ids":["s"],"color":"blue"},
            {"op":"move_object","object_id":"s","dx":3,"dy":4}
        ]});
        let result = apply(&registry, &args).unwrap();
        assert_eq!(result["changed"], true);
        let entry = &registry.entries[&id];
        assert_eq!(
            transaction::list_snapshots(&registry, entry).unwrap().len(),
            1
        );
        let bytes = std::fs::read(dir.path().join(entry.working())).unwrap();
        let document = crate::xml::parse(&bytes, 100_000).unwrap();
        let index = ObjectIndex::new(&document, None).unwrap();
        assert!(index.get("r").is_err());
        let new = index.get("s").unwrap();
        assert_eq!(new.get_property_no_ns("width").as_deref(), Some("4"));
        assert_eq!(
            new.get_property_no_ns("style").as_deref(),
            Some("fill:blue")
        );
        assert_eq!(
            new.get_property_no_ns("transform").as_deref(),
            Some("translate(3,4)")
        );
    }

    #[test]
    fn ambiguous_targets_refuse_without_committing_earlier_edits() {
        let svg = br#"<svg><rect id="r"/><g id="s"/><circle id="s"/></svg>"#;
        let (dir, registry, id) = fixture(svg);
        let single = json!({"op":"set_fill","object_ids":["s"],"color":"red"});
        assert_eq!(
            apply(&registry, &json!({"doc_id":id,"edits":[single]})).unwrap_err(),
            "ambiguous object id in document"
        );
        let first = json!({"op":"set_fill","object_ids":["r"],"color":"red"});
        for edit in [
            json!({"op":"move_object","object_id":"s","dx":1,"dy":2}),
            json!({"op":"set_opacity","object_ids":["r","s"],"opacity":0.5}),
        ] {
            let error = apply(&registry, &json!({"doc_id":id,"edits":[first,edit]})).unwrap_err();
            assert_eq!(error, "ambiguous object id in document");
        }
        let entry = &registry.entries[&id];
        assert_eq!(
            std::fs::read(dir.path().join(entry.working())).unwrap(),
            svg
        );
        assert!(
            transaction::list_snapshots(&registry, entry)
                .unwrap()
                .is_empty()
        );
    }
}
