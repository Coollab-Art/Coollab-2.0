//! What any widget showing a value a controller can drive adds to it - the Inspector's values,
//! the playback bar's speed, play / pause and reset: its right-click menu mapping a control onto
//! the value or removing one, the controls mapped onto it beside it - a broken one saying why,
//! one waiting to pick the value up where it is - and Learn mode's cell selecting it for the next
//! control moved.

use crate::command::commands::controllers;
use crate::command::{CommandId, CommandQueue};
use crate::command_button::{command_button_with, with_chords_text};
use crate::controllers::Controllers;
use crate::document::{ControllerMapping, MappingId, ValueAddress};
use crate::errors::show_error_body;
use crate::mappable_value::ValueSources;
use control::pickup_position;
use egui::{Button, Response, RichText, Ui};

/// What a widget showing a value reads of its mappings.
#[derive(Clone, Copy)]
pub struct MappingContext<'a> {
    pub sources: ValueSources<'a>,
    pub controllers: &'a Controllers,
}

/// After `response`, the widget showing the value at `target`, the controls mapped onto it; the
/// widget's right-click menu maps a control onto it or removes one.
pub fn show_mappings(
    ui: &mut Ui,
    context: MappingContext,
    target: &ValueAddress,
    response: Response,
    commands: &mut CommandQueue,
) {
    let mappings: Vec<(MappingId, &ControllerMapping)> =
        (context.sources.document.controller_mappings_of(target)).collect();
    response.context_menu(|ui| controller_menu(ui, target, &mappings, commands));
    for (id, mapping) in &mappings {
        mapping_badge(ui, context, *id, mapping);
    }
    if context.controllers.is_learning(target) && !context.controllers.learn_mode {
        let text = with_chords_text(
            ui.ctx(),
            "Move a control, or cancel",
            controllers::StopLearning::ID,
        );
        ui.label(RichText::new(text).weak());
    }
}

/// In Learn mode, what stands for the value at `target` in place of its widget: selected, the
/// next control moved maps onto it. Named `name` when given, its state said on hover; else its
/// state is its text.
pub fn learn_mode_cell(
    ui: &mut Ui,
    context: MappingContext,
    target: &ValueAddress,
    name: Option<&str>,
    commands: &mut CommandQueue,
) {
    let selected = context.controllers.is_learning(target);
    let mapped = (context.sources.document.controller_mappings_of(target))
        .next()
        .is_some();
    let state = match (selected, mapped) {
        (true, _) => "Move a control to map it",
        (false, true) => "Mapped - click to map another control",
        (false, false) => "Click, then move a control",
    };
    let response = match name {
        Some(name) => ui.selectable_label(selected, name).on_hover_text(state),
        None => ui.selectable_label(selected, state),
    };
    if response.clicked() && !selected {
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
fn mapping_badge(ui: &mut Ui, context: MappingContext, id: MappingId, mapping: &ControllerMapping) {
    let control = &mapping.mapping.control;
    let warn = ui.visuals().warn_fg_color;
    let value = match mapping.verify(context.sources) {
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
    let waiting = (context.controllers.takeover(id))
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
