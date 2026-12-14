//! The Controllers window - the devices connected and the MIDI ports that could not be opened,
//! Learn mode, and every controller mapping of the project with what it does, editable - and the
//! virtual controller's window, both opened from the View menu.

use crate::command::commands::{
    audio_window, controllers, controllers_window, history, virtual_controller,
};
use crate::command::{CoalesceKey, CommandQueue};
use crate::command_button::{command_button, command_button_with};
use crate::controller_widgets::MappingContext;
use crate::controllers::Controllers;
use crate::document::{ControllerMapping, Document, MappingId};
use crate::errors::show_error_body;
use crate::mappable_value::ValueSources;
use crate::number_widget::{NumberWidget, Shown, gesture_ended};
use crate::widgets::{Enabled, add_enabled};
use control::{
    Action, BUTTON_COUNT, ButtonAction, Control, ControlChangeId, ControlKind, MappedRange,
    Mapping, RangeScale, Reading, ReadingMode, RelativeEncoding, SLIDER_COUNT, SetBy, Takeover,
    VirtualController,
};
use egui::{Button, ComboBox, Grid, RichText, Sense, Ui, Window};
use slots::{Domain, DragSpeed, ValueRange, ValueType};
use strum::IntoEnumIterator;

/// The View menu: each window of the editor, opened or closed.
pub fn show_view_menu(ui: &mut Ui, commands: &mut CommandQueue, controllers: &Controllers) {
    let controllers_window = if controllers.window_open {
        command_button::<controllers_window::Close>(ui, commands, selected("Controllers"))
    } else {
        command_button::<controllers_window::Open>(ui, commands, Button::new("Controllers"))
    };
    let label = "Virtual controller";
    let virtual_controller = if controllers.virtual_controller_open {
        command_button::<virtual_controller::Close>(ui, commands, selected(label))
    } else {
        command_button::<virtual_controller::Open>(ui, commands, Button::new(label))
    };
    let audio_window = if controllers.audio_window_open {
        command_button::<audio_window::Close>(ui, commands, selected("Audio"))
    } else {
        command_button::<audio_window::Open>(ui, commands, Button::new("Audio"))
    };
    if controllers_window.clicked() || virtual_controller.clicked() || audio_window.clicked() {
        ui.close();
    }
}

/// A menu item for a window open, which clicking closes.
fn selected(label: &str) -> Button<'_> {
    Button::new(label).selected(true)
}

pub fn show_controllers_window(
    ctx: &egui::Context,
    context: MappingContext,
    commands: &mut CommandQueue,
) {
    let MappingContext {
        sources,
        controllers,
    } = context;
    if !controllers.window_open {
        return;
    }
    let mut open = true;
    Window::new("Controllers").open(&mut open).show(ctx, |ui| {
        ui.horizontal(|ui| {
            let learn_mode = controllers.learn_mode;
            command_button_with(
                ui,
                commands,
                Button::new("Learn mode").selected(learn_mode),
                controllers::SetLearnMode { on: !learn_mode },
            )
            .on_hover_text("Click a value in the Inspector or the playback bar, then move a control to map it; again for the next value");
            if !controllers.virtual_controller_open {
                command_button::<virtual_controller::Open>(
                    ui,
                    commands,
                    Button::new("Virtual controller"),
                );
            }
        });
        ui.label(RichText::new("Devices").strong());
        for device in controllers.devices().connected() {
            ui.label(device.to_string());
        }
        // Beside the opened ones, so a controller missing from them says why, the MIDI status
        // saying it too while this window is closed.
        for (index, port) in controllers.devices().unopened_midi_ports().iter().enumerate() {
            let warn = ui.visuals().warn_fg_color;
            ui.colored_label(warn, format!("{} (not opened)", port.device));
            ui.indent(("unopened_midi_port", index), |ui| {
                show_error_body(ui, &port.error);
            });
        }
        ui.separator();
        ui.label(RichText::new("Mappings").strong());
        let mappings: Vec<_> = sources.document.controller_mappings().collect();
        if mappings.is_empty() {
            ui.weak("None yet: right-click a value in the Inspector, or the speed, play or reset of the playback bar, to map a controller to it.");
            return;
        }
        Grid::new("controller_mappings")
            .num_columns(5)
            .striped(true)
            .show(ui, |ui| {
                for header in ["Control", "Drives", "", "What it does", ""] {
                    ui.label(RichText::new(header).weak());
                }
                ui.end_row();
                for (id, mapping) in mappings {
                    mapping_row(ui, sources, id, mapping, commands);
                    ui.end_row();
                }
            });
    });
    if !open {
        commands.push(controllers_window::Close);
    }
}

/// The control of `mapping`, what it drives - a UiNode's input, or the preview's - whether it
/// does, what it does, and a button removing it.
fn mapping_row(
    ui: &mut Ui,
    sources: ValueSources,
    id: MappingId,
    mapping: &ControllerMapping,
    commands: &mut CommandQueue,
) {
    ui.label(mapping.mapping.control.to_string());
    ui.label(mapping.target.label(sources.document));
    match mapping.verified_value(sources) {
        Ok(_) => ui.label("Drives it"),
        Err(error) => ui
            .colored_label(ui.visuals().warn_fg_color, "Broken")
            .on_hover_ui(|ui| {
                show_error_body(ui, &error);
            }),
    };
    ui.horizontal(|ui| {
        action_editor(ui, id, &mapping.mapping, commands);
        // Only a control change can be an endless encoder.
        if let Some(control) = mapping.mapping.control.control_change() {
            let reading = sources.document.control_reading(&control);
            reading_editor(ui, id, &control, reading, commands);
        }
    });
    command_button_with(
        ui,
        commands,
        Button::new("Remove"),
        controllers::Remove { mapping: id },
    );
}

/// What a mapping does, edited: a continuous control's range, scale and takeover, a
/// button's action onto a Bool.
fn action_editor(ui: &mut Ui, id: MappingId, mapping: &Mapping, commands: &mut CommandQueue) {
    match &mapping.action {
        Action::Continuous { range, takeover } => {
            range_editor(ui, id, range, mapping.learned_for, commands);
            ComboBox::from_id_salt(("takeover", id))
                .selected_text(takeover_label(*takeover))
                .show_ui(ui, |ui| {
                    for option in [Takeover::Pickup, Takeover::Jump, Takeover::ValueScaling] {
                        if ui
                            .selectable_label(option == *takeover, takeover_label(option))
                            .clicked()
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
                        if ui
                            .selectable_label(option == *button, button_label(&option))
                            .clicked()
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

/// A range of numbers' ends, onto a value of `value_type`, dragged as one undo entry each.
fn range_editor(
    ui: &mut Ui,
    id: MappingId,
    range: &MappedRange,
    value_type: ValueType,
    commands: &mut CommandQueue,
) {
    let (span, step, scale) = match range {
        MappedRange::Numbers { range, step, scale } => (*range, *step, *scale),
        MappedRange::Options(_) => {
            ui.label("Through its options");
            return;
        }
        MappedRange::Bool => {
            ui.label("On past the middle");
            return;
        }
    };
    let speed = DragSpeed::across(span);
    let mut ends = [span.min.0, span.max.0];
    let mut released = false;
    for (end, hover) in ends
        .iter_mut()
        .zip(["At one end of the control", "At the other end"])
    {
        let response = if value_type.is_integer() {
            let mut integer = end.round() as i64;
            let response = ui.add(NumberWidget::new(&mut integer).speed(speed));
            *end = integer as f64;
            response
        } else {
            ui.add(
                NumberWidget::new(end)
                    .speed(speed)
                    .shown(Shown::of(Some(value_type))),
            )
        };
        released |= gesture_ended(&response.on_hover_text(hover));
    }
    let [min, max] = ends;
    if (min, max) != (span.min.0, span.max.0) {
        commands.push(controllers::SetRange {
            mapping: id,
            range: MappedRange::Numbers {
                range: ValueRange::new(min, max),
                step,
                scale,
            },
        });
    }
    if released {
        commands.push(history::EndEntry {
            key: CoalesceKey::ControllerMapping(id),
        });
    }
    ComboBox::from_id_salt(("scale", id))
        .selected_text(scale_label(scale))
        .show_ui(ui, |ui| {
            for option in RangeScale::iter() {
                let enabled = Enabled::when(
                    option.verify_spans(span).is_ok(),
                    "Give the range two ends of one sign, neither at 0, to spread it logarithmically",
                );
                let response = add_enabled(
                    ui,
                    enabled,
                    Button::selectable(option == scale, scale_label(option)),
                );
                if response.clicked() && option != scale {
                    commands.push(controllers::SetRange {
                        mapping: id,
                        range: MappedRange::Numbers {
                            range: span,
                            step,
                            scale: option,
                        },
                    });
                }
            }
        })
        .response
        .on_hover_text("How the control's travel spreads over the range");
}

/// How `control`'s values are read, as positions or as an encoder's steps: a pick is never revised
/// by what the control sends. Salted by the row of the mapping `id`, since each mapping of the
/// control shows it.
fn reading_editor(
    ui: &mut Ui,
    id: MappingId,
    control: &ControlChangeId,
    reading: Reading,
    commands: &mut CommandQueue,
) {
    let selected = match reading.set_by {
        SetBy::Detected { settled: false } => {
            format!("{} (detecting)", reading_label(reading.mode))
        }
        SetBy::Detected { settled: true } => format!("{} (detected)", reading_label(reading.mode)),
        SetBy::Chosen => reading_label(reading.mode).to_owned(),
    };
    ComboBox::from_id_salt(("reading", id))
        .selected_text(selected)
        .show_ui(ui, |ui| {
            let modes = std::iter::once(ReadingMode::Absolute)
                .chain(RelativeEncoding::iter().map(ReadingMode::Relative));
            for mode in modes {
                let is_chosen = reading.set_by == SetBy::Chosen && reading.mode == mode;
                if ui
                    .selectable_label(is_chosen, reading_label(mode))
                    .on_hover_text(reading_hint(mode))
                    .clicked()
                    && !is_chosen
                {
                    commands.push(controllers::SetReading {
                        control: control.clone(),
                        mode,
                    });
                }
            }
        })
        .response
        .on_hover_text("A knob or fader sends positions; an endless encoder sends steps, written as its firmware does. Detected from what the control sends until you pick one, for every mapping of this control");
}

fn scale_label(scale: RangeScale) -> &'static str {
    match scale {
        RangeScale::Linear => "Linear",
        RangeScale::Logarithmic => "Logarithmic",
    }
}

fn reading_label(mode: ReadingMode) -> &'static str {
    match mode {
        ReadingMode::Absolute => "Positions",
        ReadingMode::Relative(RelativeEncoding::TwosComplement) => "Steps (1 / 127)",
        ReadingMode::Relative(RelativeEncoding::BinaryOffset) => "Steps (65 / 63)",
        ReadingMode::Relative(RelativeEncoding::SignMagnitude) => "Steps (1 / 65)",
    }
}

/// What each reading expects the control to send.
fn reading_hint(mode: ReadingMode) -> &'static str {
    match mode {
        ReadingMode::Absolute => "A knob or a fader: each value is where it stands",
        ReadingMode::Relative(RelativeEncoding::TwosComplement) => {
            "An endless encoder sending 1 for a step up, 127 for a step down"
        }
        ReadingMode::Relative(RelativeEncoding::BinaryOffset) => {
            "An endless encoder sending 65 for a step up, 63 for a step down"
        }
        ReadingMode::Relative(RelativeEncoding::SignMagnitude) => {
            "An endless encoder sending 1 for a step up, 65 for a step down"
        }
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
                        let mut position =
                            virtual_controller.slider_position(slider).unwrap_or(0.0);
                        let widget = NumberWidget::new(&mut position)
                            .domain(Some(Domain::UNIT))
                            .shown(Shown::InPercent);
                        let response = (ui.add(widget))
                            .on_hover_text(drives(document, ControlKind::Slider(slider as u8)));
                        if response.changed() {
                            commands.push(virtual_controller::MoveSlider { slider, position });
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
                        commands.push(virtual_controller::PressButton {
                            button,
                            pressed: down,
                        });
                    }
                }
            });
        });
    if !open {
        commands.push(virtual_controller::Close);
    }
}

/// What the virtual controller's control `kind` drives, as a hover says it.
fn drives(document: &Document, kind: ControlKind) -> String {
    let control: Control = VirtualController::control(kind);
    let targets: Vec<String> = (document.controller_mappings())
        .filter(|(_, mapping)| mapping.mapping.control == control)
        .map(|(_, mapping)| mapping.target.label(document))
        .collect();
    match targets.as_slice() {
        [] => "Drives nothing: right-click a value in the Inspector or the playback bar to map it"
            .to_owned(),
        targets => format!("Drives {}", targets.join(", ")),
    }
}
