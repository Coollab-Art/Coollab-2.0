use crate::random::random_u64;
pub use runtime::NodeId;
pub use scene_format::SceneId;
use utils::{Result, ResultExt};

/// Where this session's UiNode ids come from, the only place one is made.
/// Session state, not document state: the random `site` is what keeps ids
/// unique across sessions, so the counter can start over every time.
pub struct NodeIdMinter {
    site: u64,
    next_counter: u64,
}

impl NodeIdMinter {
    pub fn new() -> Result<Self> {
        Ok(Self {
            site: random_u64().context("could not draw a random session id for node identities")?,
            next_counter: 0,
        })
    }

    pub fn mint(&mut self) -> NodeId {
        let id = NodeId::new(self.site, self.next_counter);
        self.next_counter += 1;
        id
    }
}

/// A fresh [`SceneId`], drawn at random.
pub fn new_scene_id() -> Result<SceneId> {
    Ok(SceneId::from_raw(
        random_u64().context("could not draw a random id for the scene")?,
    ))
}

utils::hex_id!(
    /// Identifies a file of the project - what its file in the project's
    /// `assets` folder is named after. Drawn at random when the file is
    /// added, never derived from anything the user changes. See
    /// `208-Project Assets.md`.
    AssetId,
    "asset"
);

impl AssetId {
    pub fn new() -> Result<Self> {
        Ok(Self::from_raw(
            random_u64().context("could not draw a random id for the asset")?,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A UiNode id as the documents saved so far hold one, in either form
    /// they write it: it reads back the same, and writes back unchanged.
    #[test]
    fn a_saved_node_id_reads_back() {
        let saved = r#"{"site":31,"counter":3}"#;
        let id: NodeId = serde_json::from_str(saved).unwrap();
        assert_eq!(id, "1f:3".parse().unwrap());
        assert_eq!(serde_json::to_string(&id).unwrap(), saved);
    }
}
