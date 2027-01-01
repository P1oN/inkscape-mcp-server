//! Typed ID/label edits preserve supported reference syntax; ambiguous forms refuse staging.
use crate::{
    arguments,
    document::{Registry, elements},
    style, transaction,
};
use libxml::tree::{Document, Namespace, Node};
use regex::Regex;
use serde_json::{Value, json};
use std::{collections::HashSet, sync::LazyLock};
const INK: &str = "http://www.inkscape.org/namespaces/inkscape";
const XLINK: &str = "http://www.w3.org/1999/xlink";
static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9_.:-]*$").unwrap());
pub(crate) fn set_namespaced(
    node: &mut libxml::tree::Node,
    document: &Document,
    uri: &str,
    key: &str,
    value: &str,
) -> Result<(), String> {
    set_namespaced_from(node, document, uri, key, value, 0)
}
fn set_namespaced_from(
    node: &mut libxml::tree::Node,
    document: &Document,
    uri: &str,
    key: &str,
    value: &str,
    first_prefix: usize,
) -> Result<(), String> {
    let namespace = if let Some(ns) = node
        .get_namespaces(document)
        .into_iter()
        .find(|ns| ns.get_href() == uri && !ns.get_prefix().is_empty())
    {
        ns
    } else {
        let declared = node.get_namespaces(document);
        let mut index = first_prefix;
        let prefix = loop {
            let prefix = format!("ns{index}");
            if !declared.iter().any(|ns| ns.get_prefix() == prefix) {
                break prefix;
            }
            index += 1;
        };
        Namespace::new(&prefix, uri, node).map_err(|_| "identity namespace unavailable")?
    };
    node.set_property_ns(key, value, &namespace)
        .map_err(|_| "identity edit failed".into())
}
pub(crate) fn set_inkscape(
    node: &mut libxml::tree::Node,
    document: &Document,
    key: &str,
    value: &str,
) -> Result<(), String> {
    set_namespaced(node, document, INK, key, value)
}
/// Newly qualified SVG objects consume ns0 in the reference's detached builder.
/// Reuse any in-scope Inkscape prefix, otherwise begin at ns1. Avoid shadowing
/// existing prefixes so serialized element namespaces remain unchanged.
pub(crate) fn set_inkscape_new_svg(
    node: &mut libxml::tree::Node,
    document: &Document,
    key: &str,
    value: &str,
) -> Result<(), String> {
    set_namespaced_from(node, document, INK, key, value, 1)
}
struct ReferenceEdit {
    key: String,
    ns: Option<Namespace>,
    value: String,
}

/// Collect and rewrite through the same token walk. A consumer can decline to
/// change any given ID (e.g. a clone's references outside the copied subtree).
fn map_references(
    node: &Node,
    mut replace: impl FnMut(&str) -> Option<String>,
) -> Result<Vec<ReferenceEdit>, String> {
    let mut edits = Vec::new();
    for ((key, ns), value) in node.get_properties_ns() {
        let direct = matches!(key.as_str(), "href" | "connection-start" | "connection-end");
        let css = crate::css_assets::css_property(&key);
        if !direct && !css && !value.contains("url(") {
            continue;
        }
        let mut remap = |url: &str| -> Result<Option<String>, String> {
            let Some(id) = url.trim().strip_prefix('#').filter(|id| !id.is_empty()) else {
                return Ok(None);
            };
            let id = crate::engine_input::decode_uri_component(id)
                .map_err(|_| "cannot safely inspect encoded SVG reference")?;
            replace(&id)
                .map(|new| crate::engine_input::fragment_uri(&new))
                .transpose()
        };
        let updated = if direct {
            remap(&value)?
        } else {
            let rewritten = crate::css_assets::rewrite(&value, remap)
                .map_err(|_| "cannot safely inspect CSS references")?;
            (rewritten != value).then_some(rewritten)
        };
        if let Some(new) = updated {
            let supported = match (
                key.as_str(),
                ns.as_ref().map(Namespace::get_href).as_deref(),
            ) {
                ("href", None | Some(XLINK))
                | ("connection-start" | "connection-end", Some(INK)) => true,
                (_, None) => css,
                _ => false,
            };
            if !supported {
                return Err("cannot safely rewrite an unsupported SVG reference".into());
            }
            edits.push(ReferenceEdit {
                key,
                ns,
                value: new,
            });
        }
    }
    Ok(edits)
}

pub(crate) fn references(node: &Node) -> Result<HashSet<String>, String> {
    let mut refs = HashSet::new();
    map_references(node, |id| {
        refs.insert(id.to_owned());
        None
    })?;
    Ok(refs)
}

pub(crate) fn rewrite_references(
    nodes: &mut [Node],
    mapping: &std::collections::HashMap<String, String>,
) -> Result<(), String> {
    // Plan first so unsupported references fail before changing any attribute.
    let mut edits = Vec::new();
    for (i, node) in nodes.iter().enumerate() {
        for edit in map_references(node, |id| mapping.get(id).cloned())? {
            edits.push((i, edit));
        }
    }
    for (i, ReferenceEdit { key, ns, value }) in edits {
        let node = &mut nodes[i];
        match ns {
            Some(ns) => node.set_property_ns(&key, &value, &ns),
            None => node.set_property(&key, &value),
        }
        .map_err(|_| "identity edit failed")?;
    }
    Ok(())
}
pub struct Mutation {
    id: String,
    new_id: Option<String>,
    label: Option<String>,
    pub params: Value,
}
impl Mutation {
    pub fn build(args: &Value) -> Result<Self, String> {
        let id = args["object_id"]
            .as_str()
            .ok_or("object_id must be a string")?
            .to_owned();
        let new_id = arguments::string(args, "new_id")?.map(str::to_owned);
        let label = arguments::string(args, "label")?.map(str::to_owned);
        if new_id.is_none() && label.is_none() {
            return Err("rename_object requires at least one of new_id / label".into());
        }
        if let Some(value) = &new_id
            && !ID.is_match(value)
        {
            return Err(format!("invalid object id: {}", style::python_repr(value)));
        }
        if let Some(value) = &label {
            let length = value.chars().count();
            if length > 256 {
                return Err(format!("label too long: {length} > 256 characters"));
            }
            if value
                .chars()
                .any(|c| matches!(c as u32,0..=8|11..=12|14..=31|127..=159))
            {
                return Err("label contains forbidden control characters".into());
            }
        }
        let params = json!({"object_id":id,"new_id":new_id,"label":label});
        Ok(Self {
            id,
            new_id,
            label,
            params,
        })
    }
    pub fn mutate(&self, document: &mut Document) -> Result<String, String> {
        let mut nodes = elements(
            document
                .get_root_element()
                .ok_or("document could not be parsed safely")?,
        );
        let mut target = crate::object_index::ObjectIndex::from_nodes(&nodes).get(&self.id)?;
        let mut changes = Vec::new();
        if let Some(new) = &self.new_id {
            if new == &self.id {
                return Err("new_id is the same as the current id".into());
            }
            if nodes
                .iter()
                .any(|n| n.get_property_no_ns("id").as_ref() == Some(new))
            {
                return Err(format!("id already in use: {}", style::python_repr(new)));
            }
            crate::structure::reject_stylesheets(document)?;
            for node in &nodes {
                for key in ["begin", "end", "aria-labelledby", "aria-describedby"] {
                    if node
                        .get_property_no_ns(key)
                        .is_some_and(|v| v.contains(&self.id))
                    {
                        return Err(
                            "rename cannot safely preserve timing or accessibility references"
                                .into(),
                        );
                    }
                }
            }
            for node in &nodes {
                for key in ["fill", "stroke"] {
                    if node.get_property_no_ns(key).is_some_and(|value| {
                        value == format!("#{}", self.id) && style::color(&value).is_ok()
                    }) {
                        return Err(
                            "rename cannot safely distinguish an ID reference from a color".into(),
                        );
                    }
                }
            }
            rewrite_references(
                &mut nodes,
                &std::collections::HashMap::from([(self.id.clone(), new.clone())]),
            )?;
            target
                .set_property("id", new)
                .map_err(|_| "identity edit failed")?;
            changes.push(format!(
                "id {} -> {}",
                style::python_repr(&self.id),
                style::python_repr(new)
            ));
        }
        if let Some(label) = &self.label {
            set_inkscape(&mut target, document, "label", label)?;
            changes.push(format!("label -> {}", style::python_repr(label)));
        }
        Ok(format!("renamed object: {}", changes.join("; ")))
    }
}
pub fn apply(registry: &Registry, args: &Value) -> Result<Value, String> {
    let id = args["doc_id"].as_str().ok_or("doc_id must be a string")?;
    let mutation = Mutation::build(args)?;
    transaction::apply_dom(
        registry,
        id,
        "rename_object",
        mutation.params.clone(),
        "medium",
        None,
        |document| mutation.mutate(document),
    )
}

pub fn build_info() -> serde_json::Value {
    serde_json::json!({"version": env!("CARGO_PKG_VERSION"), "revision": env!("INKSCAPE_MCP_REVISION"), "build_id": env!("INKSCAPE_MCP_BUILD_ID")})
}
pub fn release() -> String {
    format!(
        "inkscape-mcp-rust@{}+{}.{}",
        env!("CARGO_PKG_VERSION"),
        env!("INKSCAPE_MCP_REVISION"),
        env!("INKSCAPE_MCP_BUILD_ID")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(source: &[u8]) -> (tempfile::TempDir, Registry, String) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("source.svg"), source).unwrap();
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
    fn duplicate_encodes_literal_percent_and_reserved_bytes_in_fragment_ids() {
        let source = br##"<svg xmlns="http://www.w3.org/2000/svg">
          <g id="g"><linearGradient id="p%20"/><rect id="r#?" fill="url(#p%2520)"/><use href="#r%23%3F"/></g>
        </svg>"##;
        let (_dir, registry, id) = fixture(source);
        let result = crate::duplicate::apply(
            &registry,
            &json!({"doc_id":id,"object_id":"g","new_id":"clone"}),
        )
        .unwrap();
        assert_eq!(result["changed"], true);
        let bytes = registry
            .workspace
            .read(0, &registry.entries[&id].working(), 100_000)
            .unwrap();
        let doc = crate::xml::parse(&bytes, 100_000).unwrap();
        let children = doc.get_root_element().unwrap().get_child_elements()[1].get_child_elements();
        let gradient = children[0].get_property_no_ns("id").unwrap();
        let rect = children[1].get_property_no_ns("id").unwrap();
        assert!(gradient.starts_with("p%20-"));
        assert!(rect.starts_with("r#?-"));
        let fill = children[1].get_property_no_ns("fill").unwrap();
        assert!(
            fill.contains(&format!("#p%2520-{}", &gradient["p%20-".len()..])),
            "{fill}"
        );
        assert_eq!(
            children[2].get_property_no_ns("href").unwrap(),
            format!("#r%23%3F-{}", &rect["r#?-".len()..])
        );
        let report = crate::validate::document(&registry, &id).unwrap();
        assert_eq!(report["error_count"], 0, "{report}");
    }

    #[test]
    fn rename_and_validation_agree_on_local_css_and_href_fragments() {
        let source = br##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:x="http://www.w3.org/1999/xlink">
            <defs><linearGradient id="grad"/></defs>
            <rect fill="url(#grad)" stroke="URL('#grad')" mask="u\72l(&quot;#grad&quot;)"
                  style="fill:var(--p, URL('#%67rad'));font-family:'url(#grad)';/*url(#grad)*/stroke:url(file.svg#grad)"/>
            <use x:href="#%67rad" href="#grad"/>
            <rect filter="URL(#missing)"/>
        </svg>"##;
        let (dir, registry, id) = fixture(source);
        let id = id.as_str();
        let result = crate::batch::apply(
            &registry,
            &json!({"doc_id":id, "edits":[
                {"op":"rename_object","object_id":"grad","new_id":"sky"}
            ]}),
        )
        .unwrap();
        assert_eq!(result["changed"], true);
        let bytes = registry
            .workspace
            .read(0, &registry.entries[id].working(), 100_000)
            .unwrap();
        let doc = crate::xml::parse(&bytes, 100_000).unwrap();
        let children = doc.get_root_element().unwrap().get_child_elements();
        for attr in ["fill", "stroke", "mask"] {
            let value = children[1].get_property_no_ns(attr).unwrap();
            assert!(value.contains("#sky"), "{attr} = {value}");
        }
        let style = children[1].get_property_no_ns("style").unwrap();
        assert!(style.contains("#sky"));
        assert!(
            style.ends_with("font-family:'url(#grad)';/*url(#grad)*/stroke:url(file.svg#grad)")
        );
        assert_eq!(
            children[2].get_property_ns("href", XLINK).as_deref(),
            Some("#sky")
        );
        assert_eq!(
            children[2].get_property_no_ns("href").as_deref(),
            Some("#sky")
        );
        let report = crate::validate::document(&registry, id).unwrap();
        let missing = report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| v["code"] == "missing_id")
            .map(|v| v["locator"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(missing, ["missing"]);
        assert_eq!(
            std::fs::read(dir.path().join("source.svg")).unwrap(),
            source
        );
    }

    #[test]
    fn unresolvable_or_ambiguous_rename_fails_before_rewriting_any_attribute() {
        for extra in [
            r#"<rect id="grad"/>"#,
            r#"<path fill="url(a b)"/>"#,
            r##"<path href="#%XX"/>"##,
            r##"<path xmlns:q="urn:custom" q:fill="url(#grad)"/>"##,
            r#"<style>#g\72 ad {fill:blue}</style>"#,
        ] {
            let input = format!(r#"<svg><rect id="grad"/><use fill="url(#grad)"/>{extra}</svg>"#);
            let mut doc = crate::xml::parse(input.as_bytes(), 4096).unwrap();
            let before = crate::xml::serialize(&doc);
            assert!(
                Mutation::build(&json!({"object_id":"grad","new_id":"sky"}))
                    .unwrap()
                    .mutate(&mut doc)
                    .is_err()
            );
            assert_eq!(before, crate::xml::serialize(&doc));
        }
    }

    #[test]
    fn label_attribute_keeps_its_namespace_when_default_namespace_matches() {
        let mut document = crate::xml::parse(
            br#"<svg xmlns="http://www.inkscape.org/namespaces/inkscape" id="r"/>"#,
            4096,
        )
        .unwrap();
        Mutation::build(&json!({"object_id":"r","label":"Object"}))
            .unwrap()
            .mutate(&mut document)
            .unwrap();
        let root = document.get_root_element().unwrap();
        assert_eq!(
            root.get_property_ns("label", INK).as_deref(),
            Some("Object")
        );
        assert_eq!(root.get_property_no_ns("label"), None);
        assert!(document.to_string().contains("ns0:label=\"Object\""));
    }
    #[test]
    fn hex_id_color_ambiguity_refuses_before_mutation() {
        let mut document =
            crate::xml::parse(br##"<svg><rect id="abc" fill="#abc"/></svg>"##, 4096).unwrap();
        let before = document.to_string();
        assert!(
            Mutation::build(&json!({"object_id":"abc","new_id":"object"}))
                .unwrap()
                .mutate(&mut document)
                .is_err()
        );
        assert_eq!(before, document.to_string());
    }
    #[test]
    fn unsupported_stylesheet_refuses_before_id_change() {
        let mut document = crate::xml::parse(
            br##"<svg><style>#r{fill:red}</style><rect id="r"/></svg>"##,
            4096,
        )
        .unwrap();
        let before = document.to_string();
        assert!(
            Mutation::build(&json!({"object_id":"r","new_id":"new"}))
                .unwrap()
                .mutate(&mut document)
                .is_err()
        );
        assert_eq!(before, document.to_string());
    }
}
