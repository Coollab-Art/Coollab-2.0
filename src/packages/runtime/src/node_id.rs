use utils::{Error, OptionExt, Result};

/// Identifies a UiNode for as long as its document exists, across saves and
/// across peers: `site` is drawn at random once per session, `counter` counts
/// up within it, so two sessions - or two people - can never make the same
/// id. Never recycled. Made by the app (the editor's `NodeIdMinter`), never
/// by the runtime or the compiler, which only carry it. See
/// `196-Node and Wire Identity.md` in `egui-noodle` for why identity is the
/// application's. Serialized as its text (`Display`): a document stores a
/// number as a float, which a 64-bit `site` does not survive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId {
    site: u64,
    counter: u64,
}

impl NodeId {
    /// The `counter`th id of the session `site`: for the app's minter, which
    /// draws `site` at random, and for tests.
    pub fn new(site: u64, counter: u64) -> Self {
        Self { site, counter }
    }
}

/// What placed a call: its identity across recompiles, which tells apart the calls of two
/// placements of one scene, and the UiNode its errors and costs point at. A call a UiNode of the
/// scene compiled places has that UiNode alone; one a particle scene's pack brings, the pack
/// UiNode, then the UiNodes inside it leading to the one placing it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CallSite {
    /// The UiNode of the scene compiled: the one placing the call, or the outermost pack
    /// bringing it.
    pub ui_node: NodeId,
    /// The UiNodes inside `ui_node`, the outermost first, down to the one placing the call;
    /// empty for a call `ui_node` places itself.
    pub inner: Vec<NodeId>,
}

impl CallSite {
    pub fn of_ui_node(ui_node: NodeId) -> Self {
        Self {
            ui_node,
            inner: Vec::new(),
        }
    }
}

/// Its UiNodes' ids, the outermost first, separated by `/`: a call of a UiNode of the scene
/// compiled is its own id.
impl std::fmt::Display for CallSite {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.ui_node)?;
        for node in &self.inner {
            write!(formatter, "/{node}")?;
        }
        Ok(())
    }
}

/// `error`, attached to `node`, the UiNode it concerns, if there is one: what
/// a UI points at.
pub fn attached_to_ui_node(error: Error, node: Option<NodeId>) -> Error {
    match node {
        Some(node) => error.attach(node),
        None => error,
    }
}

/// How a document keys its UiNodes: `site` in hex, then `counter`.
impl std::fmt::Display for NodeId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{:x}:{}", self.site, self.counter)
    }
}

/// The inverse of `Display`.
impl std::str::FromStr for NodeId {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self> {
        let parsed = text.split_once(':').and_then(|(site, counter)| {
            Some(Self {
                site: u64::from_str_radix(site, 16).ok()?,
                counter: counter.parse().ok()?,
            })
        });
        parsed.with_internal_context(|| format!("'{text}' is not a UiNode id"))
    }
}

impl serde::Serialize for NodeId {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> serde::Deserialize<'de> for NodeId {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let text = <String as serde::Deserialize>::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

impl schemars::JsonSchema for NodeId {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "NodeId".into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        <String as schemars::JsonSchema>::json_schema(generator)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text form a saved document keys its UiNodes by: it must keep
    /// reading, and write back the same.
    #[test]
    fn a_saved_id_reads_back_as_it_was_written() {
        let id: NodeId = "1f:3".parse().unwrap();
        assert_eq!(id, NodeId::new(0x1f, 3));
        assert_eq!(id.to_string(), "1f:3");
    }

    /// Serialized as the text a document keys it by: a number would be stored as a float,
    /// which a 64-bit `site` does not survive.
    #[test]
    fn an_id_serializes_as_its_text_and_back() {
        let id = NodeId::new(u64::MAX, 3);
        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(json, format!("\"{id}\""));
        assert_eq!(serde_json::from_str::<NodeId>(&json).unwrap(), id);
    }

    #[test]
    fn text_that_is_no_id_is_an_error() {
        for text in ["", "1f", "zz:3", "1f:-3", "1f:3:4"] {
            assert!(text.parse::<NodeId>().is_err(), "{text}");
        }
    }
}
