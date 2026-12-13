//! A value a controller can drive, in the Inspector: its label's right-click
//! menu mapping a control onto it or removing one, the controls mapped onto it
//! beside it - a broken one saying why, one waiting to pick the value up where
//! it is - and Learn mode's cell selecting it for the next control moved.

use crate::command::commands::controllers;
use crate::command::{CommandId, CommandQueue};
use crate::command_button::{command_button_with, with_chords_text};
use crate::controllers::Controllers;
use crate::document::{ControllerMapping, MappingId, ValueAddress};
use crate::errors::show_error_body;
use crate::mappable_value::ValueSources;
use control::pickup_position;
use egui::{Button, Label, RichText, Sense, Ui};

/// `label`, whose right-click menu maps a control onto `target` or removes
/// one, and the controls mapped onto it.
pub(super) fn mappable_label(
    ui: &mut Ui,
    sources: ValueSources,
    controllers: &Controllers,
    target: &ValueAddress,
    label: &str,
    commands: &mut CommandQueue,
) {
    let mappings: Vec<(MappingId, &ControllerMapping)> =
        sources.document.controller_mappings_of(target).collect();
    ui.horizontal(|ui| {
        let response = ui.add(Label::new(label).sense(Sense::click()));
        response
            .on_hover_text("Right-click to map a controller to it")
            .context_menu(|ui| controller_menu(ui, target, &mappings, commands));
        for (id, mapping) in &mappings {
            mapping_badge(ui, sources, controllers, *id, mapping);
        }
        if controllers.is_learning(target) && !controllers.learn_mode {
            let text = with_chords_text(
                ui.ctx(),
                "Move a control, or cancel",
                controllers::StopLearning::ID,
            );
            ui.label(RichText::new(text).weak());
        }
    });
}

/// In Learn mode, what stands for a value a controller can drive: selected,
/// the next control moved maps onto it.
pub(super) fn learn_mode_cell(
    ui: &mut Ui,
    sources: ValueSources,
    controllers: &Controllers,
    target: &ValueAddress,
    commands: &mut CommandQueue,
) {
    let selected = controllers.is_learning(target);
    let mapped = sources
        .document
        .controller_mappings_of(target)
        .next()
        .is_some();
    let text = match (selected, mapped) {
        (true, _) => "Move a control to map it",
        (false, true) => "Mapped - click to map another control",
        (false, false) => "Click, then move a control",
    };
    if ui.selectable_label(selected, text).clicked() && !selected {
        commands.push(controllers::Learn {
            target: target.clone(),
        });
    }
}

fn controller_menu(
    ui: &mut Ui,
    target: &ValueAddress,
    mappings: &[(MappingId, &ControllerMapping)],
    commands: &mut CommandQueue,
) {
    let learn = controllers::Learn {
        target: target.clone(),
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

/// The control of `mapping`: why it drives nothing when it is broken, where it is while it waits
/// to pick the value up.
fn mapping_badge(
    ui: &mut Ui,
    sources: ValueSources,
    controllers: &Controllers,
    id: MappingId,
    mapping: &ControllerMapping,
) {
    let control = &mapping.mapping.control;
    let warn = ui.visuals().warn_fg_color;
    let value = match mapping.verify(sources) {
        Ok(value) => value,
        Err(error) => {
            ui.label(RichText::new(format!("{} (broken)", control.kind)).color(warn))
                .on_hover_ui(|ui| {
                    ui.label(format!("{control} drives nothing:"));
                    show_error_body(ui, &error);
                });
            return;
        }
    };
    let waiting = (controllers.takeover(id))
        .and_then(|takeover| pickup_position(&mapping.mapping.action, &value.current, takeover));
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
