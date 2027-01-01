//! Native style kernel; validation is eager and mutation stays in the shared transaction.

use crate::{document::Registry, object_index::ObjectIndex, transaction};
use cssparser::{Parser, Token};
use indexmap::IndexMap;
use libxml::tree::{Document, Node};
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;

static COLOR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:#[0-9a-fA-F]{3,4}|#[0-9a-fA-F]{6}|#[0-9a-fA-F]{8}|[A-Za-z]{1,32}|(?:rgb|rgba|hsl|hsla)\([0-9.,%/ \t]+\))$").unwrap()
});
static PAINT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^url\(\s*#([A-Za-z_][A-Za-z0-9_.:-]*)\s*\)(?:\s+(\S.*))?$").unwrap()
});
static LENGTH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9]*\.?[0-9]+(?:px|pt|pc|mm|cm|in|em|ex|rem|%)?$").unwrap());
pub fn python_repr(value: &str) -> String {
    let quote = if value.contains('\'') && !value.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut result = String::from(quote);
    for character in value.chars() {
        match character {
            '\n' => result.push_str("\\n"),
            '\r' => result.push_str("\\r"),
            '\t' => result.push_str("\\t"),
            '\\' => result.push_str("\\\\"),
            character if character == quote => {
                result.push('\\');
                result.push(character);
            }
            character if character.is_control() => {
                result.push_str(&format!("\\x{:02x}", character as u32))
            }
            character => result.push(character),
        }
    }
    result.push(quote);
    result
}

pub fn color(raw: &str) -> Result<String, String> {
    let value = raw.trim();
    if value.is_empty() {
        return Err("colour value is empty".into());
    }
    if !COLOR.is_match(value) {
        return Err(format!("invalid colour value: {}", python_repr(value)));
    }
    let lower = value.to_lowercase();
    Ok(if lower.contains('(') {
        lower.chars().filter(|c| !c.is_whitespace()).collect()
    } else {
        lower
    })
}

pub fn paint(raw: &str) -> Result<String, String> {
    if let Some(capture) = PAINT.captures(raw.trim()) {
        let reference = format!("url(#{})", &capture[1]);
        return match capture.get(2) {
            Some(fallback) => Ok(format!("{reference} {}", color(fallback.as_str())?)),
            None => Ok(reference),
        };
    }
    color(raw)
}

pub fn color_key(raw: &str) -> String {
    let lower = raw.trim().to_lowercase();
    if let Some(hex) = lower.strip_prefix('#')
        && matches!(hex.len(), 3 | 4)
        && hex.chars().all(|c| c.is_ascii_hexdigit())
    {
        return format!("#{}", hex.chars().flat_map(|c| [c, c]).collect::<String>());
    }
    if ["rgb(", "rgba(", "hsl(", "hsla("]
        .iter()
        .any(|prefix| lower.starts_with(prefix))
    {
        lower.chars().filter(|c| !c.is_whitespace()).collect()
    } else {
        lower
    }
}

pub fn length(raw: &str) -> Result<String, String> {
    let value = raw.trim();
    if !LENGTH.is_match(value) {
        return Err(format!("invalid length value: {}", python_repr(value)));
    }
    Ok(value.into())
}
pub fn format_num(value: f64) -> Result<String, String> {
    if !value.is_finite() {
        return Err("number must be finite".into());
    }
    let formatted = format!("{value:.6}");
    let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
    Ok(if trimmed.is_empty() || trimmed == "-0" {
        "0".into()
    } else {
        trimmed.to_owned()
    })
}

fn opacity(value: f64) -> Result<String, String> {
    if !(0.0..=1.0).contains(&value) {
        return Err("opacity must be between 0 and 1".into());
    }
    format_num(value)
}

const INVALID_STYLE: &str = "cannot safely edit unsupported inline CSS";
struct Declaration {
    value: std::ops::Range<usize>,
    important: bool,
}

/// Keep byte spans into the original declaration list. In particular, quoted
/// strings and nested functions may contain semicolons. Only the winning
/// declaration's value is replaced, preserving other declarations verbatim.
fn inline(raw: &str) -> Result<IndexMap<String, Declaration>, &'static str> {
    if raw.bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 1 {
        return Err(INVALID_STYLE);
    }
    let mut parser = Parser::new(raw);
    parser.set_nested_block_limit(32);
    let mut result = IndexMap::<String, Declaration>::new();
    while let Some((_, token)) = component(&mut parser)? {
        let name = match token {
            Token::Semicolon => continue,
            Token::Ident(name) if name.starts_with("--") => name.to_string(),
            Token::Ident(name) => name.to_ascii_lowercase(),
            _ => return Err(INVALID_STYLE),
        };
        parser.expect_colon().map_err(|_| INVALID_STYLE)?;
        let mut value = None;
        let mut important = false;
        while let Some((start, token)) = component(&mut parser)? {
            match token {
                Token::Semicolon => break,
                Token::Delim('!') if !important => {
                    parser
                        .expect_ident_matching("important")
                        .map_err(|_| INVALID_STYLE)?;
                    important = true;
                }
                _ if important => return Err(INVALID_STYLE),
                _ => {
                    let end = parser.position().byte_index();
                    value.get_or_insert(start..end).end = end;
                }
            }
        }
        let Some(value) = value else {
            if name.starts_with("--") {
                continue;
            }
            return Err(INVALID_STYLE);
        };
        if important || result.get(&name).is_none_or(|old| !old.important) {
            result.insert(name, Declaration { value, important });
        }
    }
    Ok(result)
}

// CSS readers accept implicit string, comment and block termination at EOF.
// Appending a property in that state could silently swallow the new edit.
fn component<'a>(parser: &mut Parser<'a>) -> Result<Option<(usize, Token<'a>)>, &'static str> {
    loop {
        let start = parser.position();
        let Ok(token) = parser.next_including_whitespace_and_comments().cloned() else {
            return Ok(None);
        };
        let source = parser.slice_from(start);
        match &token {
            Token::WhiteSpace(_) => continue,
            Token::Comment(_) if source.ends_with("*/") && source.len() >= 4 => continue,
            Token::Comment(_) => return Err(INVALID_STYLE),
            Token::QuotedString(_) | Token::UnquotedUrl(_) => {
                let close = if matches!(token, Token::QuotedString(_)) {
                    &source[..1]
                } else {
                    ")"
                };
                let Some(body) = source.get(1..).and_then(|s| s.strip_suffix(close)) else {
                    return Err(INVALID_STYLE);
                };
                if body.bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 1 {
                    return Err(INVALID_STYLE);
                }
            }
            Token::Function(_)
            | Token::ParenthesisBlock
            | Token::SquareBracketBlock
            | Token::CurlyBracketBlock => {
                let end = parser
                    .parse_nested_block(|inner| {
                        inner.expect_no_error_token()?;
                        Ok::<_, cssparser::ParseError<()>>(inner.position())
                    })
                    .map_err(|_| INVALID_STYLE)?;
                if parser.position() == end {
                    return Err(INVALID_STYLE);
                }
            }
            _ if token.is_parse_error() => return Err(INVALID_STYLE),
            _ => (),
        }
        return Ok(Some((start.byte_index(), token)));
    }
}

pub(crate) fn parse_declarations(raw: &str) -> Result<IndexMap<String, String>, &'static str> {
    Ok(inline(raw)?
        .into_iter()
        .map(|(name, declaration)| (name, raw[declaration.value].to_owned()))
        .collect())
}

pub fn declarations(node: &Node) -> Result<IndexMap<String, String>, &'static str> {
    parse_declarations(&node.get_property_no_ns("style").unwrap_or_default())
}

fn set_property(
    node: &mut Node,
    property: &str,
    value: &str,
    compare_color: bool,
) -> Result<(), String> {
    update_property(node, property, value, |current| {
        if compare_color {
            color_key(current) == color_key(value)
        } else {
            current == value
        }
    })
}

/// An equal presentation attribute can still lose to a stylesheet rule.
/// Callers such as set_font explicitly require an inline declaration.
pub(crate) fn write_property(node: &mut Node, property: &str, value: &str) -> Result<(), String> {
    update_property(node, property, value, |_| false)
}

fn update_property(
    node: &mut Node,
    property: &str,
    value: &str,
    already_set: impl FnOnce(&str) -> bool,
) -> Result<(), String> {
    let mut raw = node.get_property_no_ns("style").unwrap_or_default();
    let properties = inline(&raw)?;
    let declaration = properties.get(property);
    let attribute = node.get_property_no_ns(property);
    let current = declaration
        .map(|d| &raw[d.value.clone()])
        .or(attribute.as_deref());
    if current.is_some_and(already_set) {
        return Ok(());
    }
    if let Some(d) = declaration {
        raw.replace_range(d.value.clone(), value);
    } else {
        if !raw.is_empty() {
            raw.push(';');
        }
        raw.push_str(property);
        raw.push(':');
        raw.push_str(value);
    }
    node.set_property("style", &raw)
        .map_err(|_| "style edit failed")?;
    if attribute.is_some() {
        node.remove_property_no_ns(property)
            .map_err(|_| "style edit failed")?;
    }
    Ok(())
}

pub struct Mutation {
    ids: Vec<String>,
    properties: Vec<(String, String, bool)>,
    summary: String,
    pub params: Value,
}

impl Mutation {
    pub fn build(tool: &str, arguments: &Value) -> Result<Self, String> {
        let ids: Vec<String> = arguments["object_ids"]
            .as_array()
            .ok_or("object_ids must be a list")?
            .iter()
            .map(|id| {
                id.as_str()
                    .map(str::to_owned)
                    .ok_or("object_ids must contain strings".to_string())
            })
            .collect::<Result<_, _>>()?;
        let mut properties = Vec::new();
        let mut parts = Vec::new();
        let mut params = json!({"object_ids":ids});
        if tool == "set_fill" || tool == "set_stroke" {
            if let Some(raw) = crate::arguments::string(arguments, "color")? {
                let value = paint(raw)?;
                let compare = !value.starts_with("url(");
                properties.push((
                    if tool == "set_fill" { "fill" } else { "stroke" }.into(),
                    value,
                    compare,
                ));
                parts.push("color");
                params["color"] = json!(raw);
            } else if tool == "set_fill" {
                return Err("color must be a string".into());
            } else {
                params["color"] = Value::Null;
            }
            if tool == "set_stroke" {
                params["width"] = arguments.get("width").cloned().unwrap_or(Value::Null);
                if let Some(raw) = crate::arguments::string(arguments, "width")? {
                    let value = length(raw)?;
                    properties.push(("stroke-width".into(), value, false));
                    parts.push("width");
                }
            }
        }
        params["opacity"] = arguments.get("opacity").cloned().unwrap_or(Value::Null);
        if let Some(value) = crate::arguments::optional_number(arguments, "opacity")? {
            params["opacity"] = json!(value);
            properties.push((
                match tool {
                    "set_fill" => "fill-opacity",
                    "set_stroke" => "stroke-opacity",
                    _ => "opacity",
                }
                .into(),
                opacity(value)?,
                false,
            ));
            parts.push("opacity");
        } else if tool == "set_opacity" {
            return Err("opacity must be a number between 0 and 1".into());
        }
        if tool == "set_stroke" && parts.is_empty() {
            return Err("set_stroke requires at least one of color, width, opacity".into());
        }
        let count = ids.len();
        let plural = if count == 1 { "object" } else { "objects" };
        let summary = if tool == "set_stroke" {
            format!("set stroke {} on {count} {plural}", parts.join("/"))
        } else {
            format!(
                "set {} on {count} {plural}",
                if tool == "set_fill" {
                    "fill"
                } else {
                    "opacity"
                }
            )
        };
        Ok(Self {
            ids,
            properties,
            summary,
            params,
        })
    }

    pub fn mutate(&self, document: &mut Document) -> Result<String, String> {
        let only = match self.ids.as_slice() {
            [id] => Some(id.as_str()),
            _ => None,
        };
        self.mutate_indexed(&ObjectIndex::new(document, only)?)
    }

    pub(crate) fn mutate_indexed(&self, index: &ObjectIndex) -> Result<String, String> {
        if self.ids.is_empty() {
            return Err("no target object ids supplied".into());
        }
        let mut targets = self
            .ids
            .iter()
            .map(|id| index.get(id))
            .collect::<Result<Vec<_>, _>>()?;
        for target in &mut targets {
            for (name, value, compare) in &self.properties {
                set_property(target, name, value, *compare)?;
            }
        }
        Ok(self.summary.clone())
    }
}

pub fn apply(registry: &Registry, tool: &str, arguments: &Value) -> Result<Value, String> {
    let id = arguments["doc_id"]
        .as_str()
        .ok_or("doc_id must be a string")?;
    let mutation = Mutation::build(tool, arguments)?;
    transaction::apply_dom(
        registry,
        id,
        tool,
        mutation.params.clone(),
        "medium",
        None,
        |document| mutation.mutate(document),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edits_only_the_winning_inline_value_and_preserves_unrelated_bytes() {
        for (raw, expected) in [
            (
                "font-family:'A;B';fill:blue;--Accent:green;stroke:var(--Accent)",
                "font-family:'A;B';fill:red;--Accent:green;stroke:var(--Accent)",
            ),
            (
                r"/*;*/ F\69ll : /*keep*/var(--x, rgb(0,0,0)) !IMPORTANT;fill:blue;",
                r"/*;*/ F\69ll : /*keep*/red !IMPORTANT;fill:blue;",
            ),
            (
                "stroke:url(data:a;b);--К:var(--Accent);fill:blue /* tail */",
                "stroke:url(data:a;b);--К:var(--Accent);fill:red /* tail */",
            ),
            (
                "--x:';fill:blue;';stroke:blue",
                "--x:';fill:blue;';stroke:blue;fill:red",
            ),
        ] {
            let mut d = crate::xml::parse(br#"<svg id="r"/>"#, 4096).unwrap();
            let mut root = d.get_root_element().unwrap();
            root.set_property("style", raw).unwrap();
            let m =
                Mutation::build("set_fill", &json!({"object_ids":["r"],"color":"red"})).unwrap();
            m.mutate(&mut d).unwrap();
            assert_eq!(root.get_property_no_ns("style").as_deref(), Some(expected));
            let after = crate::xml::serialize(&d);
            m.mutate(&mut d).unwrap();
            assert_eq!(crate::xml::serialize(&d), after);
            assert_eq!(declarations(&root).unwrap()["fill"], "red");
        }
    }

    #[test]
    fn unsupported_inline_syntax_is_not_silently_dropped() {
        for raw in [
            "fill:blue;broken",
            "stroke:blue\\",
            "fill:blue;/*",
            "fill:blue;stroke:var(--x",
            "font-family:'Aa",
            "fill:url(#a",
            "fill:url(a b)",
            "fill:green !broken",
        ] {
            let mut d = crate::xml::parse(br#"<svg id="r"/>"#, 4096).unwrap();
            d.get_root_element()
                .unwrap()
                .set_property("style", raw)
                .unwrap();
            let before = crate::xml::serialize(&d);
            let m =
                Mutation::build("set_fill", &json!({"object_ids":["r"],"color":"red"})).unwrap();
            assert!(m.mutate(&mut d).is_err(), "{raw}");
            assert_eq!(crate::xml::serialize(&d), before);
        }
    }

    #[test]
    fn foreign_paint_and_style_attributes_do_not_affect_edits_or_noops() {
        for attrs in [
            r#"q:fill="red""#,
            r#"q:style="fill:red""#,
            r#"q:fill="red" fill="black" q:style="fill:green""#,
        ] {
            let source = format!(r#"<svg xmlns:q="urn:example"><rect id="r" {attrs}/></svg>"#);
            let mut document = crate::xml::parse(source.as_bytes(), 4096).unwrap();
            let before = crate::xml::serialize(&document);
            let foreign =
                document.get_root_element().unwrap().get_child_elements()[0].get_properties_ns();
            let mutation =
                Mutation::build("set_fill", &json!({"object_ids":["r"],"color":"red"})).unwrap();
            mutation.mutate(&mut document).unwrap();
            assert_ne!(crate::xml::serialize(&document), before);
            let target = &document.get_root_element().unwrap().get_child_elements()[0];
            assert_eq!(
                target.get_property_no_ns("style").as_deref(),
                Some("fill:red")
            );
            assert!(target.get_property_no_ns("fill").is_none());
            for ((key, ns), value) in foreign {
                if let Some(ns) = ns {
                    assert_eq!(target.get_property_ns(&key, &ns.get_href()), Some(value));
                }
            }
            let edited = crate::xml::serialize(&document);
            mutation.mutate(&mut document).unwrap();
            assert_eq!(crate::xml::serialize(&document), edited);
        }
    }

    #[test]
    fn foreign_ids_never_select_or_shadow_an_svg_target() {
        let mut document = crate::xml::parse(
            br#"<svg xmlns:q="urn:example"><rect q:id="r" id="s"/><rect id="r"/><rect q:id="foreign"/></svg>"#,
            4096,
        )
        .unwrap();
        Mutation::build("set_fill", &json!({"object_ids":["r"],"color":"red"}))
            .unwrap()
            .mutate(&mut document)
            .unwrap();
        let children = document.get_root_element().unwrap().get_child_elements();
        assert!(children[0].get_property_no_ns("style").is_none());
        assert_eq!(
            children[1].get_property_no_ns("style").as_deref(),
            Some("fill:red")
        );
        let before = crate::xml::serialize(&document);
        assert_eq!(
            Mutation::build(
                "set_fill",
                &json!({"object_ids":["foreign"],"color":"blue"})
            )
            .unwrap()
            .mutate(&mut document)
            .unwrap_err(),
            "object id not found in document"
        );
        assert_eq!(crate::xml::serialize(&document), before);
    }

    #[test]
    fn invalid_optional_types_cannot_be_ignored_by_a_partial_edit() {
        for arguments in [
            json!({"object_ids":["r"],"color":123,"width":"2"}),
            json!({"object_ids":["r"],"color":"red","width":2}),
            json!({"object_ids":["r"],"color":"red","opacity":"wrong"}),
        ] {
            assert!(Mutation::build("set_stroke", &arguments).is_err());
        }
        let mutation = Mutation::build(
            "set_fill",
            &json!({"object_ids":["r"],"color":"red","opacity":"0.5"}),
        )
        .unwrap();
        assert_eq!(mutation.params["opacity"], 0.5);
    }

    #[test]
    fn css_injection_external_paint_and_case_sensitive_references() {
        for value in [
            "red;display:none",
            "url(http://example.com/a)",
            "javascript:alert(1)",
            "rgb(1,\n2,3)",
        ] {
            assert!(paint(value).is_err());
        }
        assert_eq!(paint("url( #Gradient ) RED").unwrap(), "url(#Gradient) red");
        assert_eq!(color_key("#aBc"), "#aabbcc");
        let mut document = crate::xml::parse(
            br##"<svg><rect id="r" fill="#ABC"/><rect id="s" fill="url(#Gradient)"/></svg>"##,
            4096,
        )
        .unwrap();
        let first = document.to_string();
        Mutation::build("set_fill", &json!({"object_ids":["r"],"color":"#aabbcc"}))
            .unwrap()
            .mutate(&mut document)
            .unwrap();
        assert_eq!(document.to_string(), first);
        Mutation::build(
            "set_fill",
            &json!({"object_ids":["s"],"color":"url(#gradient)"}),
        )
        .unwrap()
        .mutate(&mut document)
        .unwrap();
        assert!(document.to_string().contains("url(#gradient)"));
    }
}
