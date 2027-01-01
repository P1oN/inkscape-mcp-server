//! Unqualified SVG IDs for one staged DOM. Drop the index before editing IDs
//! or detaching nodes. Ambiguous IDs only block operations targeting that ID.
use crate::document::elements;
use libxml::tree::{Document, Node};
use std::collections::HashMap;

#[cfg(test)]
thread_local! {
    pub(crate) static BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(crate) struct ObjectIndex(HashMap<String, Option<Node>>);

impl ObjectIndex {
    /// A single lookup still scans the whole tree for duplicate IDs but
    /// does not allocate entries for unrelated objects.
    pub(crate) fn new(document: &Document, only: Option<&str>) -> Result<Self, String> {
        let root = document
            .get_root_element()
            .ok_or("document could not be parsed safely")?;
        Ok(Self::build(&elements(root), only))
    }

    pub(crate) fn from_nodes(nodes: &[Node]) -> Self {
        Self::build(nodes, None)
    }

    fn build(nodes: &[Node], only: Option<&str>) -> Self {
        #[cfg(test)]
        BUILDS.set(BUILDS.get() + 1);
        let mut objects = HashMap::new();
        for node in nodes {
            if let Some(id) = node.get_property_no_ns("id")
                && only.is_none_or(|target| target == id)
            {
                objects
                    .entry(id)
                    .and_modify(|target| *target = None)
                    .or_insert_with(|| Some(node.clone()));
            }
        }
        Self(objects)
    }

    pub(crate) fn get(&self, id: &str) -> Result<Node, String> {
        match self.0.get(id) {
            Some(Some(node)) => Ok(node.clone()),
            Some(None) => Err("ambiguous object id in document".into()),
            None => Err("object id not found in document".into()),
        }
    }
}
