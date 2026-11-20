use utils::{Error, OptionExt, Result};

/// Identifies a UiNode for as long as its document exists, across saves and
/// across peers: `site` is drawn at random once per session, `counter` counts
/// up within it, so two sessions - or two people - can never make the same
/// id. Never recycled. Made by the app (the editor's `NodeIdMinter`), never
/// by the runtime or the compiler, which only carry it: what a call's state
/// is kept under across a recompile (`CallPath`), what the op profiler counts
/// a UiNode's work against, and what an error attaches to point at a UiNode.
/// See `196-Node and Wire Identity.md` in `egui-noodle` for why identity is
/// the application's.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The text form documents saved before the id moved here key their
    /// UiNodes by: it must keep reading, and write back the same.
    #[test]
    fn a_saved_id_reads_back_as_it_was_written() {
        let id: NodeId = "1f:3".parse().unwrap();
        assert_eq!(id, NodeId::new(0x1f, 3));
        assert_eq!(id.to_string(), "1f:3");
    }

    #[test]
    fn text_that_is_no_id_is_an_error() {
        for text in ["", "1f", "zz:3", "1f:-3", "1f:3:4"] {
            assert!(text.parse::<NodeId>().is_err(), "{text}");
        }
    }
}
