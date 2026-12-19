//! What of the project the preview shows, and what a value set on an input drives there: the
//! scope of the controller mappings, and where an Input UiNode's default lands once its graph is
//! placed rather than shown.

use crate::command::CommandContext;
use crate::document::{Document, HolderId, SceneId, UiNodeKind, ValueAddress, input_id};
use crate::switchers_shown::SwitchersShown;
use runtime::ValueKey;
use slots::prelude::Value;
use slots::{SlotId, SlotPath};
use std::collections::BTreeSet;

/// What of the project the preview shows: the scene it shows, and the scenes placed by what it
/// shows, transitively. Of a Switcher shown, a clip only while its layer shows it, or fades it
/// out; a layer, its transition and its blend always.
pub struct PreviewReach<'a> {
    document: &'a Document,
    switchers_shown: &'a SwitchersShown,
    scenes: BTreeSet<SceneId>,
}

impl<'a> PreviewReach<'a> {
    /// What the preview of `ctx` shows.
    pub fn of_context(ctx: &'a CommandContext) -> Self {
        Self::of(
            ctx.document,
            ctx.node_graph.shown_scene(ctx.document),
            ctx.preview.switchers_shown(),
        )
    }

    pub fn of(
        document: &'a Document,
        root: Option<SceneId>,
        switchers_shown: &'a SwitchersShown,
    ) -> Self {
        let mut reach = Self {
            document,
            switchers_shown,
            scenes: root.into_iter().collect(),
        };
        // From the root, the scenes each scene reached places where it is shown, each once.
        let mut to_visit: Vec<SceneId> = root.into_iter().collect();
        while let Some(scene) = to_visit.pop() {
            let placed: Vec<SceneId> = (document.placements_in(scene))
                .filter(|(id, _)| reach.reaches_id((*id).into()))
                .filter_map(|(_, placement)| placement.placed.scene())
                .collect();
            for placed in placed {
                if reach.scenes.insert(placed) {
                    to_visit.push(placed);
                }
            }
        }
        reach
    }

    /// Whether the preview shows `target`; a value of its playback always.
    pub fn reaches(&self, target: &ValueAddress) -> bool {
        match target {
            ValueAddress::Input { holder, .. } => self.reaches_id(*holder),
            ValueAddress::Preview(_) | ValueAddress::PreviewEvent(_) => true,
        }
    }

    /// Whether the preview shows `holder`: a UiNode, a clip, a layer or a placement nested in one.
    pub fn reaches_id(&self, holder: HolderId) -> bool {
        let Some(scene) = self.document.scene_of(holder) else {
            return false;
        };
        if !self.scenes.contains(&scene) {
            return false;
        }
        let Some(switcher) = self.document.switcher(scene) else {
            return true;
        };
        let root = switcher.root_of(holder).node();
        match root.and_then(|node| Some((node, switcher.clips().get(&node)?))) {
            Some((clip, projected)) => {
                (self.switchers_shown).is_clip_shown(self.document, scene, (clip, projected.cell))
            }
            None => true,
        }
    }

    /// The inputs a value set on the input `slot` of `holder` drives in the preview, `reads`
    /// telling which values it reads: the input itself, but for the default of an Input UiNode
    /// whose graph the preview places rather than shows - the default copied onto each placement
    /// -, the input it declares on each placement of its graph the preview shows and reads.
    pub fn driven_inputs(
        &self,
        holder: HolderId,
        slot: &SlotId,
        reads: impl Fn(&ValueKey) -> bool,
    ) -> Vec<(HolderId, SlotId)> {
        let document = self.document;
        let is_read = |holder: HolderId, slot: &SlotId| {
            (document.unwired_input_key(holder, slot)).is_some_and(|key| reads(&key))
        };
        let itself = vec![(holder, slot.clone())];
        if is_read(holder, slot) || slot.as_str() != coollab_formats::VALUE_INPUT {
            return itself;
        }
        let (Some(node), Some(graph)) = (holder.node(), document.scene_of(holder)) else {
            return itself;
        };
        let Some(UiNodeKind::Input(input)) = document.node(node).map(|node| node.payload.node.kind())
        else {
            return itself;
        };
        let placements: Vec<(HolderId, SlotId)> = (self.scenes.iter())
            .flat_map(|scene| document.placements_in(*scene))
            .filter(|(_, placement)| placement.placed.scene() == Some(graph))
            .map(|(placement, _)| HolderId::from(placement))
            .filter(|placement| self.reaches_id(*placement))
            .filter(|placement| {
                !(document.wired_inputs(*placement)).contains(&input_id(input.id.as_str()))
            })
            .filter(|placement| is_read(*placement, &input.id))
            .map(|placement| (placement, input.id.clone()))
            .collect();
        if placements.is_empty() {
            itself
        } else {
            placements
        }
    }

    /// The value `target` drives when it is not its own ([`Self::driven_inputs`]): a placement's
    /// copy of an Input UiNode's default, which a control's takeover picks up.
    pub fn driven_value(
        &self,
        target: &ValueAddress,
        reads: impl Fn(&ValueKey) -> bool,
    ) -> Option<Value> {
        let ValueAddress::Input { holder, slot } = target else {
            return None;
        };
        let driven = self.driven_inputs(*holder, slot, reads);
        let (driven, driven_slot) = driven.first().filter(|(driven, _)| driven != holder)?;
        let values = self.document.input_values(*driven)?;
        let (value, _) = values.unwired_value(&SlotPath::of_slot(driven_slot.clone()))?;
        Some(value.into_owned())
    }
}
