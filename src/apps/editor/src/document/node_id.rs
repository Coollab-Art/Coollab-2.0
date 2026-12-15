use crate::random::random_u64;
/// Identifies a UiNode of a canvas, and in the document a placement nested in an input too, by
/// the value of its placement's id (`NodeId::placing`): what the document keys each by.
pub use coollab_formats::ui_graph::NodeId;
use runtime::{AuthoredId, TypedAuthoredId};
pub use scene_format::SceneId;
use utils::{Result, ResultExt};

/// Where this session's UiNode ids come from, the only place one is made.
/// Session state, not document state: the random `site` is what keeps ids
/// unique across sessions, so the counter can start over every time.
pub struct AuthoredIdMinter {
    site: u64,
    next_counter: u64,
}

impl AuthoredIdMinter {
    pub fn new() -> Result<Self> {
        Ok(Self {
            site: random_u64().context("could not draw a random session id for node identities")?,
            next_counter: 0,
        })
    }

    /// A fresh id, typed by what it identifies.
    pub fn mint<Id: TypedAuthoredId>(&mut self) -> Id {
        let id = AuthoredId::new(self.site, self.next_counter);
        self.next_counter += 1;
        Id::from_authored(id)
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

    /// A UiNode id as a document holds one: it reads back the same, and
    /// writes back unchanged.
    #[test]
    fn a_saved_node_id_reads_back() {
        let saved = r#""1f:3""#;
        let id: NodeId = serde_json::from_str(saved).unwrap();
        assert_eq!(id, "1f:3".parse().unwrap());
        assert_eq!(serde_json::to_string(&id).unwrap(), saved);
    }
}
