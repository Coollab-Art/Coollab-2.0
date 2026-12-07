//! The UiNodes a UiNode owns (`ui_graph::UiNode::owner`): the functions placed into its inputs
//! nothing else is wired into - their defaults, or the scenes the user picks -, which the canvas
//! hides. The document converges to holding them after each command, and after what changes it
//! off the history ([`Document::edits_converging_owned_nodes`]).

use super::{Document, Edit, NodeId, PlacedScene, UiNodeKind, input_id, output_id};
use coollab_formats::places_a_function;
use coollab_formats::ui_graph::{DefaultToPlace, Owner, defaults_to_place, owned_id};
use egui::Pos2;
use egui_noodle::{InPin, OutPin, Wire};
use scene_format::SceneId;
use slots::{InputSlot, Interface, SlotId};
use std::collections::BTreeMap;
use std::sync::Arc;
use utils::{OptionExt, Result};

impl Document {
    /// The UiNode `owner` owns for its input `input`.
    pub fn owned_at(&self, owner: NodeId, input: &SlotId) -> Option<NodeId> {
        let owned = Owner {
            node: owner,
            input: input.clone(),
        };
        (self.graph_of(owner)?.nodes())
            .find(|(_, node)| node.payload.owner() == Some(&owned))
            .map(|(id, _)| id)
    }

    /// The interface of the entry `node` places, as a scene ([`UiNodeKind::scene_or_rule_entry`]): what
    /// says which of its inputs place a function. A rule's own pins, reflected for its kernels,
    /// keep none of its Brick's carriers. `None` for an intrinsic UiNode, or one not ready.
    pub fn entry_interface(&self, node: NodeId) -> Option<&Arc<Interface>> {
        let entry = self.node(node)?.payload.kind().scene_or_rule_entry()?;
        self.compilable_scenes().interface(entry)
    }

    /// The inputs of the entry `node` places that place a function while nothing is wired into
    /// them (`coollab_formats::places_a_function`), each taking a scene picked in place of its
    /// default; none while it is not ready.
    pub fn inputs_placing_a_function(&self, node: NodeId) -> Vec<&InputSlot> {
        let Some(interface) = self.entry_interface(node) else {
            return Vec::new();
        };
        (interface.positional_inputs())
            .filter(|slot| places_a_function(slot))
            .collect()
    }

    /// The UiNodes `owner` owns, and those they own in turn, outermost first.
    pub fn owned_descendants(&self, owner: NodeId) -> Vec<NodeId> {
        let Some(graph) = self.graph_of(owner) else {
            return Vec::new();
        };
        let mut descendants = Vec::new();
        let mut owners = vec![owner];
        while let Some(owner) = owners.pop() {
            let owned = (graph.nodes())
                .filter(|(_, node)| node.payload.owner().is_some_and(|it| it.node == owner))
                .map(|(id, _)| id);
            for id in owned {
                // A cycle of owners, which only a bug makes, ends here.
                if id != owner && !descendants.contains(&id) {
                    descendants.push(id);
                    owners.push(id);
                }
            }
        }
        descendants
    }

    /// The UiNode the canvas shows `node` inside: the owner of its owner, up to one no UiNode
    /// owns; `node` itself when none owns it.
    pub fn outermost_owner(&self, node: NodeId) -> NodeId {
        let mut outermost = node;
        let mut visited = vec![node];
        while let Some(owner) = (self.node(outermost)).and_then(|it| it.payload.owner()) {
            if visited.contains(&owner.node) {
                break;
            }
            visited.push(owner.node);
            outermost = owner.node;
        }
        outermost
    }

    /// What makes the document hold the UiNodes each UiNode owns, and no other: each one whose
    /// owner is gone, or no longer reads it, or whose scene is gone, removed - its owner then
    /// places its default, or says nothing is picked; and for each input of a UiNode placing a scene or a rule
    /// nothing is wired into that places a function, the UiNodes its default places
    /// (`ui_graph::defaults_to_place`), each owned by the one it feeds and wired into it. Applied
    /// until it makes none: removing an owned UiNode orphans the ones it owns. A UiNode whose
    /// interface is not ready yet gets them once it is.
    pub fn edits_converging_owned_nodes(&self) -> Result<Vec<Edit>> {
        let orphans: Vec<Edit> = (self.nodes())
            .filter(|(id, node)| {
                let scene_gone =
                    (node.payload.scene()).is_some_and(|scene| !self.contains_scene(scene));
                node.payload
                    .owner()
                    .is_some_and(|owner| scene_gone || !self.is_wired_into_its_owner(*id, owner))
            })
            .map(|(id, _)| Edit::RemoveNode(id))
            .collect();
        if !orphans.is_empty() {
            return Ok(orphans);
        }
        let mut edits = Vec::new();
        for (id, node) in self.nodes() {
            let Some(placed) = node.payload.kind().scene_or_rule_entry() else {
                continue;
            };
            if node.payload.interface().is_none() {
                continue;
            }
            // A value its owner's default sets on an input feeds it, as a wire does.
            // A wire the graph hides counts too: the document holds it.
            let is_fed = |input: &SlotId| {
                let into = InPin {
                    node: id,
                    input: input_id(input.as_str()),
                };
                self.holds_wire_into(into) || node.payload.values_set_by_owner().contains_key(input)
            };
            // TODO(Editor) the error of a default that cannot be placed (one placing itself) shown
            // on its UiNode; until then the compile says nothing is wired into its input.
            let Ok(defaults) = defaults_to_place(self.compilable_scenes(), placed, is_fed) else {
                continue;
            };
            let scene = self.scene_of(id).internal_context("a node in no scene")?;
            for default in &defaults {
                self.push_owned_tree(&mut edits, (scene, node.pos), id, default)?;
            }
        }
        Ok(edits)
    }

    /// Whether `owner` holds a UiNode wired from `owned` into the input it owns it for.
    fn is_wired_into_its_owner(&self, owned: NodeId, owner: &Owner) -> bool {
        let into = InPin {
            node: owner.node,
            input: input_id(owner.input.as_str()),
        };
        // Hidden or not: one whose owner's pins are not read yet is hidden.
        self.wire_into(into)
            .is_some_and(|wire| wire.from.node == owned)
    }

    /// Onto `edits`, the edits adding `default` as a UiNode of the scene `scene`, at `pos`, owned
    /// by `owner` and wired into it, then its own.
    fn push_owned_tree(
        &self,
        edits: &mut Vec<Edit>,
        (scene, pos): (SceneId, Pos2),
        owner: NodeId,
        default: &DefaultToPlace,
    ) -> Result<()> {
        let id = owned_id(owner, &default.input, default.scene);
        push_owned_node_edits(
            edits,
            self.compilable_scenes(),
            (scene, pos),
            (owner, &default.input),
            (id, default.scene),
            default.values.clone(),
        )?;
        for nested in &default.placed {
            self.push_owned_tree(edits, (scene, pos), id, nested)?;
        }
        Ok(())
    }
}

/// Onto `edits`, the edits adding the UiNode `id`, placing `placed`, to the scene `scene` at
/// `pos`, owned by `owner` for its input `input` - wired into it from its first output -, its
/// inputs at `values_set_by_owner` where nothing sets them.
pub(crate) fn push_owned_node_edits(
    edits: &mut Vec<Edit>,
    scenes: &scene_format::Scenes,
    (scene, pos): (SceneId, Pos2),
    (owner, input): (NodeId, &SlotId),
    (id, placed): (NodeId, SceneId),
    values_set_by_owner: BTreeMap<SlotId, serde_json::Value>,
) -> Result<()> {
    let interface = scenes.get(placed)?.interface().ready_or_error()?;
    let output = (interface.outputs.first())
        .internal_context("a function placed into an input gives nothing")?;
    edits.push(Edit::AddNode {
        id,
        scene,
        kind: UiNodeKind::Scene(PlacedScene::new(placed)),
        pos,
    });
    edits.push(Edit::SetOwner {
        id,
        owner: Some(Owner {
            node: owner,
            input: input.clone(),
        }),
        values_set_by_owner,
    });
    edits.push(Edit::AddWire {
        wire: Wire {
            from: OutPin {
                node: id,
                output: output_id(output.contract.id.as_str()),
            },
            to: InPin {
                node: owner,
                input: input_id(input.as_str()),
            },
        },
        conversion: None,
    });
    Ok(())
}

/// How many rounds of [`Document::edits_converging_owned_nodes`] converge any document: one
/// removing each depth of orphans, one placing the defaults. More is a bug.
pub(crate) const MAX_CONVERGING_ROUNDS: usize = 64;

/// The bug of a document whose owned UiNodes do not converge.
pub(crate) fn not_converging_error() -> utils::Error {
    utils::internal_error!("the nodes placed for the inputs of others do not settle")
}
