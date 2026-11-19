use crate::random::random_u64;
use runtime::operations::AuthoredId;
pub use scene_format::SceneId;
use utils::{Error, OptionExt, Result, ResultExt, StableHasher};

/// Identifies a UiNode for as long as the document exists, across saves and
/// across peers: `site` is drawn at random once per session, `counter` counts
/// up within it, so two sessions - or two people - can never mint the same
/// id. Never recycled. Minted by [`NodeIdMinter`], never by the graph. See
/// `196-Node and Wire Identity.md` in `egui-noodle` for why identity is the
/// application's.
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
    /// The UiNode as the runtime knows it: what its scene's state is kept
    /// under, across every edit.
    pub fn authored_id(self) -> AuthoredId {
        let mut hasher = StableHasher::new();
        hasher.write(&self.site.to_le_bytes());
        hasher.write(&self.counter.to_le_bytes());
        AuthoredId(hasher.finish())
    }
}

impl std::fmt::Display for NodeId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{:x}:{}", self.site, self.counter)
    }
}

/// The inverse of `Display`, which is how the document keys its UiNodes.
impl std::str::FromStr for NodeId {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self> {
        let parsed = text.split_once(':').and_then(|(site, counter)| {
            Some(Self {
                site: u64::from_str_radix(site, 16).ok()?,
                counter: counter.parse().ok()?,
            })
        });
        parsed.with_internal_context(|| format!("'{text}' is not a node id"))
    }
}

/// Where this session's UiNode ids come from. Session state, not document
/// state: the random `site` is what keeps ids unique across sessions, so the
/// counter can start over every time.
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
        let id = NodeId {
            site: self.site,
            counter: self.next_counter,
        };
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
