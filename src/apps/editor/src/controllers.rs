//! The controllers the editor hears - MIDI devices and the virtual controller -
//! and what their moves do: each frame, the controls moved since the last one
//! become commands, a value set as a slider drag sets it, an Event triggered as
//! its button triggers it, a control learned onto the value waiting for one, or
//! the reading of an encoder's mapping as its messages reveal it.
//! See `355-Controller Mappings.md`.

use crate::command::commands::{controllers, preview};
use crate::command::{Command, CommandContext};
use crate::document::{Document, MappingId, NodeId};
use crate::errors::{Errors, Location, StatusKey};
use control::{Devices, Mapping, OpenMidi, Router, TakeoverState};
use slots::prelude::Value;
use slots::{SlotId, SlotPath};
use std::collections::BTreeSet;
use tasks::Tasks;
use utils::Result;

/// The devices, and what the session remembers of them: never saved.
pub struct Controllers {
    devices: Devices,
    /// What each mapping's control did last, for its takeover.
    router: Router<MappingId>,
    /// The mappings whose last move failed, each shown as a status until one succeeds.
    failing: BTreeSet<MappingId>,
    /// The value the next control moved maps onto, if one waits for it.
    pub learning: Option<LearnTarget>,
    /// Learn mode: a click on a value selects it for `learning` instead of
    /// editing it, for mapping many values in a row.
    pub learn_mode: bool,
    /// Whether the Controllers window is open.
    pub window_open: bool,
    /// Whether the virtual controller's window is open.
    pub virtual_controller_open: bool,
}

/// An input of a UiNode, waiting for a control to be mapped onto it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LearnTarget {
    pub node: NodeId,
    pub slot: SlotId,
}

impl Controllers {
    /// Hears the MIDI ports when `open_midi` says so, watched by a task of `tasks`, calling
    /// `wake` on each control moved, from the thread it arrives on.
    pub fn new(
        tasks: &Tasks,
        open_midi: OpenMidi,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self {
            devices: Devices::new(tasks, open_midi, wake),
            router: Router::new(),
            failing: BTreeSet::new(),
            learning: None,
            learn_mode: false,
            window_open: false,
            virtual_controller_open: false,
        }
    }

    pub fn devices(&self) -> &Devices {
        &self.devices
    }

    pub fn devices_mut(&mut self) -> &mut Devices {
        &mut self.devices
    }

    /// Where the control of the mapping `id` was last, if it has moved this
    /// session.
    pub fn takeover(&self, id: MappingId) -> Option<&TakeoverState> {
        self.router.takeover(id)
    }

    /// Whether the next control moved maps onto the input `slot` of `node`.
    pub fn is_learning(&self, node: NodeId, slot: &SlotId) -> bool {
        (self.learning.as_ref()).is_some_and(|target| target.node == node && target.slot == *slot)
    }
}

/// The commands the controls moved since the last frame issue, against the document as this
/// frame's other commands left it: the mapping learned, the value each target ends the frame at,
/// each Event triggered, each reading detection revised. A broken mapping drives nothing; one
/// failing to drive its value, and the MIDI ports failing, are statuses. A control change being
/// learned is learned a moment after its first message even if it sends no other: a frame runs
/// then.
pub fn commands_from_controls(ctx: &mut CommandContext) -> Vec<Box<dyn Command>> {
    let controllers = &mut *ctx.controllers;
    ctx.errors.set_status_from(
        StatusKey::MidiDevice,
        controllers.devices.midi_problem().map_or(Ok(()), Err),
    );
    let events = controllers.devices.drain_events();
    let document: &Document = ctx.document;
    let usable: Vec<(MappingId, (NodeId, SlotId), &Mapping)> = (document.controller_mappings())
        .filter(|(_, mapping)| document.verify_controller_mapping(mapping).is_ok())
        .map(|(id, mapping)| (id, (mapping.node, mapping.slot.clone()), &mapping.mapping))
        .collect();
    let now = ctx.tasks.now();
    let routed = controllers.router.route(
        &events,
        controllers.learning.is_some(),
        now,
        &usable,
        |(node, slot)| current_value(document, *node, slot),
    );
    if let Some(at) = controllers.router.learn_decides_at() {
        ctx.ui
            .ctx()
            .request_repaint_after(at.saturating_duration_since(now));
    }
    show_failures(
        ctx.errors,
        &mut controllers.failing,
        document,
        routed.outcomes,
    );
    let mut commands: Vec<Box<dyn Command>> = Vec::new();
    if let (Some((control, reading)), Some(target)) = (routed.learned, &controllers.learning) {
        commands.push(Box::new(controllers::Map {
            node: target.node,
            slot: target.slot.clone(),
            control,
            reading: Some(reading),
        }));
    }
    for (mapping, reading) in routed.revisions {
        commands.push(Box::new(controllers::SetReading { mapping, reading }));
    }
    for ((node, slot), value) in routed.values {
        commands.push(Box::new(controllers::DriveValue { node, slot, value }));
    }
    for (node, slot) in routed.triggers {
        commands.push(Box::new(preview::TriggerEvent { node, slot }));
    }
    commands
}

/// The value the input `slot` of `node` takes while nothing is wired into it.
fn current_value(document: &Document, node: NodeId, slot: &SlotId) -> Option<Value> {
    let node = &document.node(node)?.payload;
    let (value, _) = node.unwired_value(&SlotPath::of_slot(slot.clone()))?;
    Some(value.into_owned())
}

/// Each mapping whose move failed as a status on its UiNode, cleared once one succeeds or the
/// mapping no longer drives anything.
fn show_failures(
    errors: &mut Errors,
    failing: &mut BTreeSet<MappingId>,
    document: &Document,
    outcomes: Vec<(MappingId, Result<()>)>,
) {
    failing.retain(|id| {
        let drives = (document.controller_mapping(*id))
            .is_some_and(|mapping| document.verify_controller_mapping(mapping).is_ok());
        if !drives {
            errors.clear_status(&StatusKey::ControllerMapping(*id));
        }
        drives
    });
    for (id, outcome) in outcomes {
        let key = StatusKey::ControllerMapping(id);
        match (outcome, document.controller_mapping(id)) {
            (Ok(()), _) => {
                if failing.remove(&id) {
                    errors.clear_status(&key);
                }
            }
            (Err(error), Some(mapping)) => {
                let context = format!(
                    "driving \"{}\" with {}",
                    mapping.slot, mapping.mapping.control
                );
                errors.set_status(
                    key,
                    error.context(context),
                    Some(Location::Nodes(vec![mapping.node])),
                );
                failing.insert(id);
            }
            (Err(_), None) => {}
        }
    }
}
