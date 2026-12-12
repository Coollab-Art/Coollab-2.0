//! The Controllers window - the devices connected, Learn mode, and every
//! controller mapping of the project with what it does, editable - and the
//! virtual controller's window, both opened from the View menu.

use crate::command::commands::{controllers, history};
use crate::command::{CoalesceKey, CommandQueue};
use crate::controllers::Controllers;
use crate::document::{ControllerMapping, Document, MappingId, input_id};
use control::{
    Action, BUTTON_COUNT, ButtonAction, Control, ControlKind, MappedRange, SLIDER_COUNT, Takeover,
    VirtualController,
};
use egui::{Button, ComboBox, DragValue, Grid, RichText, Sense, Slider, Ui, Window};
use slots::ValueRange;

pub fn show_view_menu(ui: &mut Ui, commands: &mut CommandQueue, controllers: &Controllers) {
    if ui.selectable_label(controllers.window_open, "Controllers").clicked() {
        commands.push(controllers::ToggleWindow);
        ui.close();
    }
    if (ui.selectable_label(controllers.virtual_controller_open, "Virtual controller"))
        .clicked()
    {
        commands.push(controllers::ToggleVirtualController);
        ui.close();
    }
}

pub fn show_controllers_window(
    ctx: &egui::Context,
    document: &Document,
    controllers: &Controllers,
    commands: &mut CommandQueue,
) {
    if !controllers.window_open {
        return;
    }
    let mut open = true;
    Window::new("Controllers").open(&mut open).show(ctx, |ui| {
        ui.horizontal(|ui| {
            let learn_mode = (ui.selectable_label(controllers.learn_mode, "Learn mode"))
                .on_hover_text("Click a value in the Inspector, then move a control to map it; again for the next value");
            if learn_mode.clicked() {
                commands.push(controllers::ToggleLearnMode);
            }
            if ui.button("Virtual controller").clicked() {
                commands.push(controllers::ToggleVirtualController);
            }
        });
        ui.label(RichText::new("Devices").strong());
        for device in controllers.devices().connected() {
            ui.label(device.to_string());
        }
        ui.separator();
        ui.label(RichText::new("Mappings").strong());
        let mappings: Vec<_> = document.controller_mappings().collect();
        if mappings.is_empty() {
            ui.weak("None yet: right-click a value in the Inspector to map a controller to it.");
            return;
        }
        Grid::new("controller_mappings")
            .num_columns(5)
            .striped(true)
            .show(ui, |ui| {
                for (id, mapping) in mappings {
                    mapping_row(ui, document, id, mapping, commands);
                    ui.end_row();
                }
            });
    });
    if !open {
        commands.push(controllers::ToggleWindow);
    }
}

/// The control of `mapping`, what it drives, whether it does, what it does,
/// and a button removing it.
fn mapping_row(
    ui: &mut Ui,
    document: &Document,
    id: MappingId,
    mapping: &ControllerMapping,
    commands: &mut CommandQueue,
) {
    ui.label(mapping.mapping.control.to_string());
    ui.label(target_label(document, mapping));
    match document.verify_controller_mapping(mapping) {
        Ok(()) => ui.label("Drives it"),
        Err(error) => ui
            .colored_label(ui.visuals().warn_fg_color, "Broken")
            .on_hover_text(error.to_string()),
    };
    ui.horizontal(|ui| action_editor(ui, id, &mapping.mapping.action, commands));
    if ui.button("Remove").clicked() {
        commands.push(controllers::Remove { mapping: id });
    }
}

/// "Blur - radius": the UiNode and the input a mapping drives.
fn target_label(document: &Document, mapping: &ControllerMapping) -> String {
    let pin = (document.node(mapping.node))
        .and_then(|node| {
            let slot = node.payload.scene_input(input_id(mapping.pin.as_str()))?;
            Some(slot.label(node.payload.dimension()).into_owned())
        })
        .unwrap_or_else(|| mapping.pin.to_string());
    match document.node(mapping.node) {
        Some(_) => format!("{} - {pin}", document.label_of(mapping.node)),
        None => format!("a deleted node - {pin}"),
    }
}

/// What a mapping does, edited: a continuous control's range and takeover, a
/// button's action onto a Bool.
fn action_editor(ui: &mut Ui, id: MappingId, action: &Action, commands: &mut CommandQueue) {
    match action {
        Action::Continuous { range, takeover } => {
            range_editor(ui, id, range, commands);
            ComboBox::from_id_salt(("takeover", id))
                .selected_text(takeover_label(*takeover))
                .show_ui(ui, |ui| {
                    for option in [Takeover::Pickup, Takeover::Jump, Takeover::ValueScaling] {
                        if ui.selectable_label(option == *takeover, takeover_label(option)).clicked()
                            && option != *takeover
                        {
                            commands.push(controllers::SetTakeover {
                                mapping: id,
                                takeover: option,
                            });
                        }
                    }
                })
                .response
                .on_hover_text("What the control does when it is not where the value is");
        }
        Action::Button(button @ (ButtonAction::Toggle | ButtonAction::Hold)) => {
            ComboBox::from_id_salt(("button", id))
                .selected_text(button_label(button))
                .show_ui(ui, |ui| {
                    for option in [ButtonAction::Toggle, ButtonAction::Hold] {
                        if ui.selectable_label(option == *button, button_label(&option)).clicked()
                            && option != *button
                        {
                            commands.push(controllers::SetAction {
                                mapping: id,
                                action: Action::Button(option),
                            });
                        }
                    }
                });
        }
        Action::Button(button) => {
            ui.label(button_label(button));
        }
    }
}

/// A range of numbers' ends, dragged as one undo entry each.
fn range_editor(ui: &mut Ui, id: MappingId, range: &MappedRange, commands: &mut CommandQueue) {
    let MappedRange::Numbers { range: span, step } = range else {
        ui.label(match range {
            MappedRange::Options(_) => "Through its options",
            MappedRange::Bool | MappedRange::Numbers { .. } => "On past the middle",
        });
        return;
    };
    let (mut min, mut max) = (span.min.0, span.max.0);
    let from = ui.add(DragValue::new(&mut min).speed(0.01)).on_hover_text("At one end of the control");
    ui.label("to");
    let to = ui.add(DragValue::new(&mut max).speed(0.01)).on_hover_text("At the other end");
    if from.changed() || to.changed() {
        commands.push(controllers::SetRange {
            mapping: id,
            range: MappedRange::Numbers {
                range: ValueRange::new(min, max),
                step: *step,
            },
        });
    }
    if from.drag_stopped() || to.drag_stopped() || from.lost_focus() || to.lost_focus() {
        commands.push(history::EndEntry {
            key: CoalesceKey::ControllerMapping(id),
        });
    }
}

fn takeover_label(takeover: Takeover) -> &'static str {
    match takeover {
        Takeover::Pickup => "Pick up",
        Takeover::Jump => "Jump",
        Takeover::ValueScaling => "Scale",
    }
}

fn button_label(button: &ButtonAction) -> &'static str {
    match button {
        ButtonAction::Trigger => "Triggers",
        ButtonAction::Toggle => "Toggles",
        ButtonAction::Hold => "On while held",
        ButtonAction::Set(_) => "Sets its value",
        ButtonAction::NextOption(_) => "Next option",
    }
}

/// 8 sliders and 8 buttons standing in for a controller, each saying on hover
/// what it drives.
pub fn show_virtual_controller(
    ctx: &egui::Context,
    document: &Document,
    controllers: &Controllers,
    commands: &mut CommandQueue,
) {
    if !controllers.virtual_controller_open {
        return;
    }
    let virtual_controller = controllers.devices().virtual_controller();
    let mut open = true;
    Window::new("Virtual controller")
        .open(&mut open)
        .resizable(false)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                for slider in 0..SLIDER_COUNT {
                    ui.vertical(|ui| {
                        let mut position = virtual_controller.slider_position(slider).unwrap_or(0.0);
                        let response = ui
                            .add(Slider::new(&mut position, 0.0..=1.0).vertical().show_value(false))
                            .on_hover_text(drives(document, ControlKind::Slider(slider as u8)));
                        if response.changed() {
                            commands.push(controllers::MoveVirtualSlider { slider, position });
                        }
                        ui.label((slider + 1).to_string());
                    });
                }
            });
            ui.horizontal(|ui| {
                for button in 0..BUTTON_COUNT {
                    let pressed = virtual_controller.is_pressed(button);
                    let response = ui
                        .add(
                            Button::new((button + 1).to_string())
                                .selected(pressed)
                                .sense(Sense::click_and_drag()),
                        )
                        .on_hover_text(drives(document, ControlKind::Button(button as u8)));
                    let down = response.is_pointer_button_down_on();
                    if down != pressed {
                        commands.push(controllers::PressVirtualButton {
                            button,
                            pressed: down,
                        });
                    }
                }
            });
        });
    if !open {
        commands.push(controllers::ToggleVirtualController);
    }
}

/// What the virtual controller's control `kind` drives, as a hover says it.
fn drives(document: &Document, kind: ControlKind) -> String {
    let control: Control = VirtualController::control(kind);
    let targets: Vec<String> = (document.controller_mappings())
        .filter(|(_, mapping)| mapping.mapping.control == control)
        .map(|(_, mapping)| target_label(document, mapping))
        .collect();
    match targets.as_slice() {
        [] => "Drives nothing: right-click a value in the Inspector to map it".to_owned(),
        targets => format!("Drives {}", targets.join(", ")),
    }
}
