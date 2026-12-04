use super::hint;
use super::value_widgets::{color_button_gesture, range_drags};
use crate::command::commands::graph::ResetWireConversion;
use crate::command::commands::{graph, history};
use crate::command::{CoalesceKey, CommandQueue};
use crate::command_button::command_button;
use crate::document::{Document, NodeId, WirePlug};
use crate::number_widget::{NumberWidget, gesture_ended};
use crate::wire_conversion::{ChoiceLabel, remaps_a_percentage};
use egui::{RichText, Ui};
use egui_noodle::Wire;
use slots::{
    AlphaRemoval, Backdrop, ColorSpace, ColorToNumber, Domain, DomainFit, DragSpeed, FitInto,
    FrequencyUnit, PercentageToNumber, RadianceToColor, Rounding, Tempo, TimeUnit, TruthThreshold,
    ValueRange, WireReading,
};
use std::mem::discriminant;
use strum::IntoEnumIterator;
use utils::capitalized;

pub(super) fn show_wire(
    ui: &mut Ui,
    document: &Document,
    wire: Wire<NodeId>,
    commands: &mut CommandQueue,
) {
    ui.heading("Wire");
    let Some(projected) = document.projected_plug(wire) else {
        return hint(ui, "That wire is gone.");
    };
    let offer = match &projected.plug {
        WirePlug::Allowed(offer) => offer,
        WirePlug::RowsRead => {
            return hint(
                ui,
                "It applies the node it feeds to every row of what it carries: nothing to convert.",
            );
        }
        WirePlug::Refused { error, .. } => {
            ui.label(RichText::new(error.headline()).color(ui.visuals().error_fg_color));
            // A Brick passed as a function, a value wired into one of its role inputs.
            if let Some(input) = projected.plug.input_to_unplug() {
                let button = ui.button(format!("Unplug `{input}`"));
                let button = match error.fixes().first() {
                    Some(fix) => button.on_hover_text(capitalized(fix)),
                    None => button,
                };
                if button.clicked() {
                    commands.push(graph::Delete::unplugging(document, wire.from.node, input));
                }
            }
            return;
        }
        WirePlug::Unknown => return hint(ui, "One of its nodes does not load: nothing known."),
    };
    if !offer.has_choice() {
        return hint(ui, "It converts nothing there is a choice about.");
    }
    let applied = offer.applied(document.wire_conversion(wire.to));
    if applied.fell_back() {
        hint(
            ui,
            "The conversion chosen on it no longer fits its types: it is back to its default.",
        );
    }
    let current = *applied.conversion();
    let Some(target) = document
        .node(wire.to.node)
        .and_then(|node| node.payload.scene_input(wire.to.input))
    else {
        return hint(ui, "The input it feeds is gone.");
    };
    let target_range = target.display_range().both_ends();
    let mut edited = current;
    let mut released = false;
    ui.push_id(("inspector_wire", wire), |ui| {
        if let Some(reading) = &mut edited.wire_reading {
            reading_editor(ui, reading, target_range, &mut released);
        }
        if let Some(input_removal) = offer.alpha_removal() {
            alpha_editor(ui, &mut edited.alpha, input_removal, &mut released);
        }
        if let (Some(fit), Some(fit_into)) = (&mut edited.domain_fit, offer.fit_into()) {
            fit_editor(ui, fit, fit_into, &mut released);
        }
    });
    if edited != current {
        commands.push(graph::SetWireConversion {
            wire: Some(wire),
            conversion: edited,
        });
    }
    if released {
        commands.push(history::EndEntry {
            key: CoalesceKey::WireConversion(wire.to),
        });
    }
    command_button::<ResetWireConversion>(ui, commands, egui::Button::new("Reset to its default"));
}

/// `reading`, the reading of a wire into an input showing `target_range`
/// (`EditingSpec::display_range`, when it has both ends).
fn reading_editor(
    ui: &mut Ui,
    reading: &mut WireReading,
    target_range: Option<ValueRange>,
    released: &mut bool,
) {
    match reading {
        WireReading::NumberToInteger(rounding) | WireReading::Size2DToImageSize(rounding) => {
            variant_dropdown(
                ui,
                "Rounding",
                rounding,
                &Rounding::iter().collect::<Vec<_>>(),
            );
        }
        WireReading::PercentageToNumber(reading) => {
            let current_range = match reading {
                PercentageToNumber::Remap(range) => *range,
                PercentageToNumber::AsIs => target_range.unwrap_or(ValueRange::new(0.0, 1.0)),
            };
            variant_dropdown(
                ui,
                "Percentage",
                reading,
                &[
                    PercentageToNumber::AsIs,
                    PercentageToNumber::Remap(current_range),
                ],
            );
            if let PercentageToNumber::Remap(range) = reading {
                range_editor(ui, "Onto", range, false, released);
                if let Some(target_range) = target_range {
                    if ui.button("Reset to the input's range").clicked() {
                        *range = target_range;
                    }
                    if *range != target_range {
                        hint(
                            ui,
                            &format!(
                                "The input usually takes {} to {}.",
                                target_range.min.0, target_range.max.0
                            ),
                        );
                    }
                }
            }
        }
        WireReading::RadianceToColor(reading) => variant_dropdown(
            ui,
            "Shown as",
            reading,
            &RadianceToColor::iter().collect::<Vec<_>>(),
        ),
        WireReading::ColorToNumber(reading) => variant_dropdown(
            ui,
            "Read as",
            reading,
            &ColorToNumber::iter().collect::<Vec<_>>(),
        ),
        WireReading::DurationToNumber(unit) | WireReading::TimePointToNumber(unit) => {
            let tempo = match unit {
                TimeUnit::Beats(tempo) => *tempo,
                TimeUnit::Seconds | TimeUnit::Milliseconds | TimeUnit::Minutes => Tempo::DEFAULT,
            };
            variant_dropdown(
                ui,
                "In",
                unit,
                &[
                    TimeUnit::Seconds,
                    TimeUnit::Milliseconds,
                    TimeUnit::Minutes,
                    TimeUnit::Beats(tempo),
                ],
            );
            if let TimeUnit::Beats(Tempo(bpm)) = unit {
                let tempo = NumberWidget::new(&mut bpm.0)
                    .speed(DragSpeed::Linear { per_cm: 10.0 })
                    .domain(Some(Domain::POSITIVE))
                    .suffix(" BPM");
                labelled_number(ui, "Tempo", tempo, released);
            }
        }
        WireReading::FrequencyToNumber(unit) => {
            variant_dropdown(ui, "In", unit, &FrequencyUnit::iter().collect::<Vec<_>>())
        }
        // Nothing to choose: true is 1, false 0.
        WireReading::BoolToNumber => {}
        WireReading::NumberToBool(TruthThreshold(threshold)) => {
            let threshold =
                NumberWidget::new(&mut threshold.0).speed(DragSpeed::Linear { per_cm: 0.2 });
            labelled_number(ui, "True above", threshold, released);
        }
    }
}

/// `number` after `label`, `released` once it stops being dragged or typed
/// in.
fn labelled_number(ui: &mut Ui, label: &str, number: NumberWidget<'_, f64>, released: &mut bool) {
    ui.horizontal(|ui| {
        ui.label(label);
        let response = ui.add(number.width(96.0));
        *released |= gesture_ended(&response);
    });
}

/// What "over a colour" starts at: a grey, which no transparent pixel
/// mistakes for black.
const GREY_BACKDROP: Backdrop = Backdrop::new([0.5; 3]);

/// `chosen`, the alpha removal chosen on the wire: `None` for the input's
/// own, `input_removal`, which choosing again puts it back to.
fn alpha_editor(
    ui: &mut Ui,
    chosen: &mut Option<AlphaRemoval>,
    input_removal: AlphaRemoval,
    released: &mut bool,
) {
    let mut removal = chosen.unwrap_or(input_removal);
    let backdrop = match removal {
        AlphaRemoval::CompositeOver(backdrop) if backdrop != Backdrop::BLACK => backdrop,
        AlphaRemoval::CompositeOver(_) | AlphaRemoval::Drop => GREY_BACKDROP,
    };
    let options = [
        AlphaRemoval::Drop,
        AlphaRemoval::CompositeOver(Backdrop::BLACK),
        AlphaRemoval::CompositeOver(backdrop),
    ];
    let selected = match removal {
        AlphaRemoval::Drop => 0,
        AlphaRemoval::CompositeOver(backdrop) if backdrop == Backdrop::BLACK => 1,
        AlphaRemoval::CompositeOver(_) => 2,
    };
    ui.horizontal(|ui| {
        ui.label("Alpha");
        egui::ComboBox::from_id_salt("alpha")
            .selected_text(removal.label())
            .show_ui(ui, |ui| {
                for (index, option) in options.iter().enumerate() {
                    if ui
                        .selectable_label(index == selected, option.label())
                        .clicked()
                    {
                        removal = *option;
                    }
                }
            });
        if let AlphaRemoval::CompositeOver(backdrop) = &mut removal
            && *backdrop != Backdrop::BLACK
        {
            // The picker's colour is linear, a backdrop's sRGB.
            let mut linear = backdrop.in_linear_light();
            let (response, ended) =
                color_button_gesture(ui, |ui| ui.color_edit_button_rgb(&mut linear));
            if response.changed() {
                *backdrop = Backdrop::new(
                    linear.map(|channel| ColorSpace::Srgb.channel_from_linear(channel)),
                );
            }
            *released |= ended;
        }
    });
    *chosen = (removal != input_removal).then_some(removal);
}

/// `fit`, bringing what the wire carries into `fit_into`: a remap's range starts as the
/// percentage's it comes from, else as `fit_into`'s.
fn fit_editor(ui: &mut Ui, fit: &mut DomainFit, fit_into: &FitInto, released: &mut bool) {
    let bounds = fit_into.range();
    let current_range = match (*fit, fit_into) {
        (DomainFit::Remap(range), _) => range,
        (
            _,
            FitInto::PercentageRange {
                from: Some(from), ..
            },
        ) => *from,
        (DomainFit::AsIs | DomainFit::Clamp | DomainFit::Wrap, _) => {
            bounds.unwrap_or(ValueRange::new(0.0, 1.0))
        }
    };
    variant_dropdown(
        ui,
        "Out of its range",
        fit,
        &fit_into.choices(current_range),
    );
    if let DomainFit::Remap(range) = fit {
        range_editor(ui, "From", range, remaps_a_percentage(fit_into), released);
        if let Some(bounds) = bounds
            && ui.button("Reset to the input's range").clicked()
        {
            *range = bounds;
        }
    }
}

fn range_editor(
    ui: &mut Ui,
    label: &str,
    range: &mut ValueRange,
    in_percent: bool,
    released: &mut bool,
) {
    ui.horizontal(|ui| {
        ui.label(label);
        range_drags(ui, range, in_percent, released);
    });
}

/// A dropdown picking one of `options`, told apart by their variant: the
/// option of `current`'s variant is never picked again, so the data
/// `current` holds stays.
fn variant_dropdown<T: Copy + ChoiceLabel>(
    ui: &mut Ui,
    label: &str,
    current: &mut T,
    options: &[T],
) {
    ui.horizontal(|ui| {
        ui.label(label);
        egui::ComboBox::from_id_salt(label)
            .selected_text(current.label())
            .show_ui(ui, |ui| {
                for option in options {
                    let selected = discriminant(option) == discriminant(current);
                    if ui.selectable_label(selected, option.label()).clicked() && !selected {
                        *current = *option;
                    }
                }
            });
    });
}
