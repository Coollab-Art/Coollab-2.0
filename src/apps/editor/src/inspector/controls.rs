//! A value a controller can drive, in the Inspector: its label's right-click
//! menu mapping a control onto it or removing one, the controls mapped onto it
//! beside it - a broken one saying why, one waiting to pick the value up where
//! it is - and Learn mode's cell selecting it for the next control moved.

use crate::command::commands::controllers;
use crate::command::keymap::chords_label;
use crate::command::{CommandId, CommandQueue};
use crate::command_button::command_button_with;
use crate::controllers::Controllers;
use crate::document::{ControllerMapping, Document, MappingId, NodeId};
use crate::errors::show_error_body;
use control::pickup_position;
use egui::{Button, Label, RichText, Sense, Ui};
use slots::SlotId;
use slots::prelude::Value;

/// A value input of a UiNode, as the Inspector shows it now.
pub(super) struct Target<'a> {
    pub node: NodeId,
    pub pin: &'a SlotId,
    pub value: &'a Value,
}

/// `label`, whose right-click menu maps a control onto `target` or removes
/// one, and the controls mapped onto it.
pub(super) fn mappable_label(
    ui: &mut Ui,
    document: &Document,
    controllers: &Controllers,
    target: &Target,
    label: &str,
    commands: &mut CommandQueue,
) {
    let mappings: Vec<(MappingId, &ControllerMapping)> = document
        .controller_mappings_of(target.node, target.pin)
        .collect();
    ui.horizontal(|ui| {
        let response = ui.add(Label::new(label).sense(Sense::click()));
        response
            .on_hover_text("Right-click to map a controller to it")
            .context_menu(|ui| controller_menu(ui, target, &mappings, commands));
        for (id, mapping) in &mappings {
            mapping_badge(ui, document, controllers, *id, mapping, target.value);
        }
        if controllers.is_learning(target.node, target.pin) && !controllers.learn_mode {
            let cancel = chords_label(ui.ctx(), controllers::StopLearning::ID)
                .map_or_else(String::new, |chords| format!(" ({chords} cancels)"));
            ui.label(RichText::new(format!("Move a control...{cancel}")).weak());
        }
    });
}

/// In Learn mode, what stands for a value a controller can drive: selected,
/// the next control moved maps onto it.
pub(super) fn learn_mode_cell(
    ui: &mut Ui,
    document: &Document,
    controllers: &Controllers,
    node: NodeId,
    pin: &SlotId,
    commands: &mut CommandQueue,
) {
    let selected = controllers.is_learning(node, pin);
    let mapped = document.controller_mappings_of(node, pin).next().is_some();
    let text = match (selected, mapped) {
        (true, _) => "Move a control to map it",
        (false, true) => "Mapped - click to map another control",
        (false, false) => "Click, then move a control",
    };
    if ui.selectable_label(selected, text).clicked() && !selected {
        commands.push(controllers::Learn {
            node,
            pin: pin.clone(),
        });
    }
}

fn controller_menu(
    ui: &mut Ui,
    target: &Target,
    mappings: &[(MappingId, &ControllerMapping)],
    commands: &mut CommandQueue,
) {
    let learn = controllers::Learn {
        node: target.node,
        pin: target.pin.clone(),
    };
    if command_button_with(ui, commands, Button::new("Map to a controller"), learn).clicked() {
        ui.close();
    }
    for (id, mapping) in mappings {
        let remove = Button::new(format!("Remove mapping ({})", mapping.mapping.control));
        if command_button_with(ui, commands, remove, controllers::Remove { mapping: *id }).clicked()
        {
            ui.close();
        }
    }
}

/// The control of `mapping`, onto a value now `value`: why it drives nothing
/// when it is broken, where it is while it waits to pick the value up.
fn mapping_badge(
    ui: &mut Ui,
    document: &Document,
    controllers: &Controllers,
    id: MappingId,
    mapping: &ControllerMapping,
    value: &Value,
) {
    let control = &mapping.mapping.control;
    let warn = ui.visuals().warn_fg_color;
    if let Err(error) = document.verify_controller_mapping(mapping) {
        ui.label(RichText::new(format!("{} (broken)", control.kind)).color(warn))
            .on_hover_ui(|ui| {
                ui.label(format!("{control} drives nothing:"));
                show_error_body(ui, &error);
            });
        return;
    }
    let waiting = (controllers.takeover(id))
        .and_then(|takeover| pickup_position(&mapping.mapping.action, value, takeover));
    match waiting {
        Some(position) => {
            let percent = (position * 100.0).round();
            ui.label(RichText::new(format!("{} at {percent}%", control.kind)).color(warn))
                .on_hover_text(format!(
                    "{control} is not where the value is: move it past the value to pick it up"
                ));
        }
        None => {
            ui.label(RichText::new(control.kind.to_string()).weak())
                .on_hover_text(control.to_string());
        }
    }
}
