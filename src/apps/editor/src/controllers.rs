//! The controllers the editor hears - MIDI devices and the virtual controller -
//! and what their moves do: each frame, the controls moved since the last one
//! become commands, a value set as a slider drag sets it, an Event triggered as
//! its button triggers it, or a control learned onto the value waiting for one.
//! See `58-MIDI Controller.md`.

use crate::command::commands::{controllers, preview};
use crate::command::{Command, CommandContext};
use crate::document::{Document, MappingId, NodeId};
use control::{Devices, OpenMidi, TakeoverState, evaluate, learned_control};
use slots::prelude::Value;
use slots::{SlotId, SlotPath};
use std::collections::{BTreeMap, HashMap};

/// The devices, and what the session remembers of them: never saved.
pub struct Controllers {
    devices: Devices,
    /// Where each mapping's control was, for its takeover.
    takeovers: HashMap<MappingId, TakeoverState>,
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
    pub pin: SlotId,
}

impl Controllers {
    /// Hears the MIDI ports when `open_midi` says so, calling `wake` on each
    /// control moved, from the thread it arrives on.
    pub fn new(open_midi: OpenMidi, wake: impl Fn() + Send + 'static) -> Self {
        let devices = Devices::new(open_midi);
        devices.set_wake_hook(wake);
        Self {
            devices,
            takeovers: HashMap::new(),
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
        self.takeovers.get(&id)
    }
}

/// The commands the controls moved since the last frame issue: the mapping
/// learned, or each value their mappings set - two moves of one value in a
/// frame each starting from where the one before left it. A broken mapping
/// drives nothing. The devices' errors go to the error sink.
pub fn commands_from_controls(ctx: &mut CommandContext) -> Vec<Box<dyn Command>> {
    for error in ctx.controllers.devices.drain_errors() {
        ctx.errors.report(error, None);
    }
    let events = ctx.controllers.devices.drain_events();
    if events.is_empty() {
        return Vec::new();
    }
    if let Some(target) = &ctx.controllers.learning
        && let Some(learned) = learned_control(&events)
    {
        let map = controllers::Map {
            node: target.node,
            pin: target.pin.clone(),
            control: learned.control.clone(),
        };
        ctx.controllers.learning = None;
        // What the control did to be learned drives nothing.
        return vec![Box::new(map)];
    }
    let document: &Document = ctx.document;
    let mut set: BTreeMap<(NodeId, SlotId), Value> = BTreeMap::new();
    let mut commands: Vec<Box<dyn Command>> = Vec::new();
    for event in &events {
        let mappings = (document.controller_mappings())
            .filter(|(_, mapping)| mapping.mapping.control == event.control)
            .filter(|(_, mapping)| document.verify_controller_mapping(mapping).is_ok());
        for (id, mapping) in mappings {
            let target = (mapping.node, mapping.pin.clone());
            let Some(current) = (set.get(&target).cloned()).or_else(|| {
                let node = &document.node(mapping.node)?.payload;
                let (value, _) = node.unwired_value(&SlotPath::of_slot(mapping.pin.clone()))?;
                Some(value.into_owned())
            }) else {
                continue;
            };
            let takeover = ctx.controllers.takeovers.entry(id).or_default();
            match evaluate(event.motion, &mapping.mapping.action, &current, takeover) {
                Ok(None) => {}
                Ok(Some(Value::Event(_))) => commands.push(Box::new(preview::TriggerEvent {
                    node: mapping.node,
                    pin: mapping.pin.clone(),
                })),
                Ok(Some(value)) => {
                    commands.push(Box::new(controllers::DriveValue {
                        node: mapping.node,
                        pin: mapping.pin.clone(),
                        value: value.clone(),
                    }));
                    set.insert(target, value);
                }
                Err(error) => ctx.errors.report(
                    error.context(format!("driving \"{}\" with {}", mapping.pin, event.control)),
                    None,
                ),
            }
        }
    }
    commands
}
