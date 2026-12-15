//! What a widget showing a value a controller can drive adds to it, wherever it is shown.

use crate::command::commands::controllers;
use crate::command::{CommandId, CommandQueue};
use crate::command_button::{command_button_with, with_chords_text};
use crate::controllers::Controllers;
use crate::document::{ControllerMapping, MappingId, ValueAddress};
use crate::errors::show_error_body;
use crate::mappable_value::ValueSources;
use crate::widgets::context_menu;
use control::{MappableValue, pickup_position};
use egui::{Button, Response, RichText, Ui, WidgetInfo};
use utils::Result;

/// What a widget showing a value reads of its mappings: built once per frame.
#[derive(Clone, Copy)]
pub struct MappingContext<'a> {
    pub sources: ValueSources<'a>,
    pub controllers: &'a Controllers,
}

/// The mappings driving the value at `target`, gathered once for the widgets showing it.
pub type Mappings<'a> = Vec<(MappingId, &'a ControllerMapping)>;

/// What a Learn mode cell shows: its name and what a screen reader says, an icon's meaning.
#[derive(Clone, Copy)]
pub struct CellName<'a> {
    pub shown: &'a str,
    pub accessible: &'a str,
}

impl<'a> MappingContext<'a> {
    /// The mappings driving the value at `target`.
    pub fn mappings_of(&self, target: &ValueAddress) -> Mappings<'a> {
        (self.sources.document.controller_mappings_of(target)).collect()
    }
}

/// Shows `mappings`, the controls mapped onto the value at `target`, after `response`, the
/// widget showing it, and gives the widget a right-click menu mapping another control or removing
/// one; while the value waits for a control to learn, says to move one.
pub fn show_mappings(
    ui: &mut Ui,
    context: MappingContext,
    target: &ValueAddress,
    mappings: &Mappings,
    response: Response,
    commands: &mut CommandQueue,
) {
    // Opened on the widget even greyed: mapping a control onto a value never depends on whether
    // its widget can act now.
    context_menu(&response, |ui| {
        controller_menu(ui, target, mappings, commands)
    });
    if !mappings.is_empty() {
        // Resolved once for all its mappings.
        let value = target.resolve(context.sources);
        for (id, mapping) in mappings {
            let verified = (value.as_ref())
                .map_err(|error| error.clone().fix("remove the mapping"))
                .and_then(|value| mapping.verify_drives(value).map(|()| value));
            mapping_badge(ui, context.controllers, *id, mapping, verified);
        }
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
/// state is its text. `mapped` when a control is mapped onto it.
pub fn learn_mode_cell(
    ui: &mut Ui,
    context: MappingContext,
    target: &ValueAddress,
    name: Option<CellName>,
    mapped: bool,
    commands: &mut CommandQueue,
) {
    let selected = context.controllers.is_learning(target);
    let state = match (selected, mapped) {
        (true, _) => "Move a control to map it",
        (false, true) => "Mapped - click to map another control",
        (false, false) => "Click, then move a control",
    };
    let response = match name {
        Some(name) => {
            let response = ui.selectable_label(selected, name.shown);
            let enabled = response.enabled();
            response.widget_info(|| {
                WidgetInfo::selected(egui::Role::Button, enabled, selected, name.accessible)
            });
            response.on_hover_text(state)
        }
        None => ui.selectable_label(selected, state),
    };
    if response.clicked() && !selected {
        commands.push(controllers::Learn {
            target: target.clone(),
            action: None,
        });
    }
}

fn controller_menu(
    ui: &mut Ui,
    target: &ValueAddress,
    mappings: &Mappings,
    commands: &mut CommandQueue,
) {
    let learn = controllers::Learn {
        target: target.clone(),
        action: None,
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

/// The control of `mapping`: why it drives nothing when `verified` says it is broken, where it
/// is while it waits to pick the value up.
fn mapping_badge(
    ui: &mut Ui,
    controllers: &Controllers,
    id: MappingId,
    mapping: &ControllerMapping,
    verified: Result<&MappableValue>,
) {
    let control = &mapping.mapping.control;
    let warn = ui.visuals().warn_fg_color;
    let value = match verified {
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
