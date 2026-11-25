use runtime::{CallSite, NodeId};
use std::fmt::{Display, Formatter};

/// What a particle system knows a rule, a population or a Table spawner by: the UiNode placing it
/// in its scene, and the UiNodes of the scenes placing that scene inlined into the one compiled
/// (`packs`, the outermost first; none for a UiNode of the scene compiled). So two placements of
/// one scene are two independent sets, whose ids survive recompiles and relabels
/// (`295-Particle Packs.md`).
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct MemberId {
    pub packs: Vec<NodeId>,
    pub ui_node: NodeId,
}

impl MemberId {
    pub fn of_ui_node(ui_node: NodeId) -> Self {
        Self {
            packs: Vec::new(),
            ui_node,
        }
    }

    /// The one of the UiNode `ui_node` of the scene the pack UiNodes `packs` inline.
    pub fn inside(packs: &[NodeId], ui_node: NodeId) -> Self {
        Self {
            packs: packs.to_vec(),
            ui_node,
        }
    }

    /// The UiNode of the scene compiled placing it: its own, or the outermost pack inlining it.
    pub fn placing_ui_node(&self) -> NodeId {
        self.packs.first().copied().unwrap_or(self.ui_node)
    }

    /// The site of a call it places - a renderer's: what tells apart the calls of two
    /// placements of one pack, located on [`Self::placing_ui_node`].
    pub fn call_site(&self) -> CallSite {
        match self.packs.split_first() {
            Some((outermost, inner)) => CallSite {
                ui_node: *outermost,
                inner: inner.iter().copied().chain([self.ui_node]).collect(),
            },
            None => CallSite::of_ui_node(self.ui_node),
        }
    }

    /// A hash of it stable across runs and versions (`utils::stable_hash`): what a value telling
    /// it apart on the GPU derives from.
    pub fn stable_hash(&self) -> u64 {
        utils::stable_hash(&self.to_string())
    }
}

/// Its UiNodes' ids, the outermost first, separated by `/`: a UiNode's of the scene compiled
/// alone is its own.
impl Display for MemberId {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        for pack in &self.packs {
            write!(formatter, "{pack}/")?;
        }
        write!(formatter, "{}", self.ui_node)
    }
}

#[cfg(test)]
impl MemberId {
    /// The one of the UiNode `NodeId::new(site, counter)` of the scene compiled.
    pub(crate) fn new(site: u64, counter: u64) -> Self {
        Self::of_ui_node(NodeId::new(site, counter))
    }
}
