//! What holds inputs - a value set on each, a placement nested in each: a UiNode of a canvas, a
//! placement off any canvas (a Switcher's clip, one nested in an input), or a Switcher's layer.

use super::store::{HolderKind, StoredAt};
use super::switcher::ProjectedLayer;
use super::{
    Derived, DerivedEntries, Document, HeldAt, InputValues, NestedPlacement, NodeId, PlacementAt,
    PlacementView, ProjectedNode, SceneId,
};
use coollab_formats::LayerId;
use egui_noodle::Node;
use runtime::AuthoredId;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use slots::SlotId;
use std::collections::BTreeMap;
use std::fmt;
use utils::{OptionExt, Result, internal_error};

/// Identifies what holds inputs.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(from = "StoredHolderId", into = "StoredHolderId")]
pub enum HolderId {
    /// A UiNode of a canvas, or a placement off any canvas, by its placement's id.
    Node(NodeId),
    Layer(LayerId),
}

/// A [`HolderId`] as it is written: a UiNode's id alone, as a value address wrote one before
/// layers held values, a layer's under `layer`.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
enum StoredHolderId {
    Node(NodeId),
    Layer { layer: LayerId },
}

impl From<StoredHolderId> for HolderId {
    fn from(stored: StoredHolderId) -> Self {
        match stored {
            StoredHolderId::Node(node) => HolderId::Node(node),
            StoredHolderId::Layer { layer } => HolderId::Layer(layer),
        }
    }
}

impl From<HolderId> for StoredHolderId {
    fn from(id: HolderId) -> Self {
        match id {
            HolderId::Node(node) => StoredHolderId::Node(node),
            HolderId::Layer(layer) => StoredHolderId::Layer { layer },
        }
    }
}

impl From<NodeId> for HolderId {
    fn from(node: NodeId) -> Self {
        HolderId::Node(node)
    }
}

impl From<LayerId> for HolderId {
    fn from(layer: LayerId) -> Self {
        HolderId::Layer(layer)
    }
}

impl HolderId {
    /// The id the runtime and the compiler carry: what its values are keyed by in its scene's
    /// value store.
    pub fn as_authored(self) -> AuthoredId {
        match self {
            HolderId::Node(node) => node.as_authored(),
            HolderId::Layer(layer) => layer.as_authored(),
        }
    }

    /// The UiNode or the placement it is; `None` for a layer.
    pub fn node(self) -> Option<NodeId> {
        match self {
            HolderId::Node(node) => Some(node),
            HolderId::Layer(_) => None,
        }
    }
}

impl fmt::Display for HolderId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HolderId::Node(node) => write!(formatter, "node {node}"),
            HolderId::Layer(layer) => write!(formatter, "layer {layer}"),
        }
    }
}

/// What holds inputs, as the projection shows it.
pub enum Holder<'a> {
    /// A UiNode of a canvas: placing a scene, or intrinsic to its own.
    Node(&'a Node<ProjectedNode>),
    /// A placement off any canvas: a clip, one nested in an input, or one a graph holds (its
    /// renderer, a step of a bridge).
    Placement(PlacementView<'a>),
    Layer(&'a ProjectedLayer),
}

impl<'a> Holder<'a> {
    /// What is set on its inputs, read through its pins.
    pub fn input_values(&self) -> InputValues<'a> {
        match self {
            Holder::Node(node) => node.payload.input_values(),
            Holder::Placement(placement) => placement.input_values(),
            Holder::Layer(layer) => layer.input_values(),
        }
    }

    /// What the projection derives of it: its pins.
    pub fn derived(&self) -> &'a Derived {
        match self {
            Holder::Node(node) => node.payload.derived(),
            Holder::Placement(placement) => placement.derived(),
            Holder::Layer(layer) => layer.derived(),
        }
    }

    /// What it is called (`ProjectedNode::name`).
    pub fn name(&self, entries: &DerivedEntries) -> String {
        match self {
            Holder::Node(node) => node.payload.name(entries),
            Holder::Placement(placement) => placement.name(entries),
            Holder::Layer(layer) => layer.name.clone(),
        }
    }

    /// The placements nested in its inputs, by input.
    pub fn nested(&self) -> &'a BTreeMap<SlotId, NestedPlacement> {
        match self {
            Holder::Node(node) => node.payload.node.nested(),
            Holder::Placement(placement) => &placement.placement.nested,
            Holder::Layer(layer) => &layer.nested,
        }
    }
}

impl Document {
    /// What holds inputs as `id`, wherever it is; `None` once it is gone.
    /// What the runtime names uid=197609(fouch) gid=197609 groups=197609 (`ValueKey::AuthoredValue`'s `of`), still in the document.
    pub fn holder_named(&self, id: AuthoredId) -> Option<HolderId> {
        self.scene_of.holder(id)
    }

    pub fn holder(&self, id: impl Into<HolderId>) -> Option<Holder<'_>> {
        match id.into() {
            HolderId::Node(node) => match self.node(node) {
                Some(node) => Some(Holder::Node(node)),
                None => Some(Holder::Placement(self.placement(node)?)),
            },
            HolderId::Layer(layer) => {
                let switcher = self.switcher(self.scene_of(layer)?)?;
                Some(Holder::Layer(switcher.layers().get(&layer)?))
            }
        }
    }

    /// Where the document stores `id`, and its scene: what an edit of it writes to.
    pub(super) fn stored_at(&self, id: impl Into<HolderId>) -> Result<(SceneId, StoredAt)> {
        let id = id.into();
        let scene = (self.scene_of(id))
            .with_internal_context(|| format!("editing {id}, which is in no scene"))?;
        let node = match id {
            HolderId::Node(node) => node,
            HolderId::Layer(_) => return Ok((scene, StoredAt::root(HolderKind::Layer, id))),
        };
        // The input of each placement down to it, innermost first, up to one stored on its own: a
        // canvas UiNode, a clip, a layer, one its graph holds off its canvas, or one nested or held
        // as a document of format 14 or older stored it, a UiNode beside its holder.
        let mut inputs = Vec::new();
        let mut at = node;
        let root = loop {
            let Some(nested) = self.nested_at(at) else {
                break match self.placement(at).map(|view| view.at) {
                    Some(PlacementAt::InCell { .. }) => StoredAt::root(HolderKind::Clip, at.into()),
                    Some(PlacementAt::Held { at: held_at, .. }) => {
                        let older = (self.graph_source_of(at).and_then(|graph| graph.held(at)))
                            .is_some_and(|held| held.of_an_older_format);
                        let kind = match (older, held_at) {
                            (true, _) => HolderKind::Node,
                            (false, HeldAt::Renderer) => HolderKind::Renderer,
                            (false, HeldAt::BridgeStep { wire, .. }) => {
                                HolderKind::BridgeStep { wire }
                            }
                        };
                        StoredAt::root(kind, at.into())
                    }
                    Some(PlacementAt::OnCanvas { .. }) | None => {
                        StoredAt::root(HolderKind::Node, at.into())
                    }
                    Some(PlacementAt::Nested { .. }) => {
                        return Err(internal_error!("{id} is nested nowhere the document knows"));
                    }
                };
            };
            if nested.of_an_older_format {
                break StoredAt::root(HolderKind::Node, at.into());
            }
            inputs.push(nested.input.clone());
            match nested.holder {
                HolderId::Node(holder) => at = holder,
                HolderId::Layer(_) => break StoredAt::root(HolderKind::Layer, nested.holder),
            }
        };
        inputs.reverse();
        Ok((scene, root.nested(inputs)))
    }
}

/// The scene each holder is in, found by its id or by the one the runtime carries
/// (`HolderId::as_authored`): ids of every kind come from one minter, so no two holders share one.
#[derive(Default, Debug, PartialEq)]
pub(super) struct ScenesOfHolders(BTreeMap<AuthoredId, (HolderId, SceneId)>);

impl ScenesOfHolders {
    pub fn insert(&mut self, holder: HolderId, scene: SceneId) {
        self.0.insert(holder.as_authored(), (holder, scene));
    }

    pub fn get(&self, holder: &HolderId) -> Option<&SceneId> {
        let (known, scene) = self.0.get(&holder.as_authored())?;
        (known == holder).then_some(scene)
    }

    pub fn contains_key(&self, holder: &HolderId) -> bool {
        self.get(holder).is_some()
    }

    pub fn remove(&mut self, holder: &HolderId) {
        if self.contains_key(holder) {
            self.0.remove(&holder.as_authored());
        }
    }

    /// The holder the runtime names `id`.
    pub fn holder(&self, id: AuthoredId) -> Option<HolderId> {
        Some(self.0.get(&id)?.0)
    }
}
