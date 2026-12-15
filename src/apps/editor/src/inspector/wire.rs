use super::hint;
use super::node::{InspectorContext, owned_inspector};
use super::value_widgets::range_drags;
use crate::command::commands::graph::ResetWireConversion;
use crate::command::commands::{graph, history};
use crate::command::{CoalesceKey, CommandQueue};
use crate::command_button::{command_button, command_button_with};
use crate::document::{AuthoredId, WirePlug};
use crate::editor_state::WidgetRenders;
use crate::number_widget::{NumberWidget, Shown, gesture_ended};
use crate::wire_conversion::{ChoiceLabel, range_label, resolution_choice_label};
use egui::{RichText, Ui};
use egui_noodle::Wire;
use slots::{
    AngleUnit, Bridge, ColorSpaceId, ColorToNumber, Domain, DragSpeed, Fit, FitTarget,
    FrequencyUnit, PercentageToNumber, RadianceToColor, ReadIn, ReadOut, ResolutionOffer,
    ResolutionSource, Rounding, Tempo, TimeUnit, TruthThreshold, ValueRange,
};
use std::mem::discriminant;
use strum::IntoEnumIterator;
use utils::capitalized;

pub(super) fn show_wire(
    ui: &mut Ui,
    context: &InspectorContext,
    wire: Wire<AuthoredId>,
    widget_renders: &mut WidgetRenders,
    commands: &mut CommandQueue,
) {
    let document = context.document();
    ui.heading("Wire");
    let Some(projected) = document.projected_plug(wire) else {
        return hint(ui, "That wire is gone.");
    };
    let offer = match &projected.plug {
        WirePlug::Allowed(offer) => offer,
        WirePlug::Bridged { bridge, offer } => {
            bridge_inspector(ui, context, wire, *bridge, widget_renders, commands);
            offer
        }
        WirePlug::Refused { error, .. } => {
            ui.label(RichText::new(error.headline()).color(ui.visuals().error_fg_color));
            // A scene passed as a function, a value wired into the input taking its argument.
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
    let current = applied.conversion().clone();
    // What the input takes - a fit's ranges, the range a percentage is remapped onto - is shown as
    // its ValueType's values are.
    let shown = Shown::of(offer.target_value_type());
    let mut edited = current.clone();
    let mut released = false;
    ui.push_id(("inspector_wire", wire), |ui| {
        // Each half shows what it applies, its default where the wire stores none, and is stored
        // once edited - as none when edited back to its default, which follows the wire's types.
        if let (Some(chosen), Some(default)) = (offer.chosen_route(&current), offer.route()) {
            let (mut read_out, mut read_in) = (chosen.read_out, chosen.read_in);
            let shown_range = || document.input_shown_range(wire.to);
            read_out_editor(ui, &mut read_out, shown, shown_range, &mut released);
            read_in_editor(ui, &mut read_in, &mut released);
            if read_out != chosen.read_out {
                edited.read_out = (read_out != default.read_out).then_some(read_out);
            }
            if read_in != chosen.read_in {
                edited.read_in = (read_in != default.read_in).then_some(read_in);
            }
        }
        if let (Some(fit), Some(target)) = (&mut edited.fit, offer.fit_into()) {
            fit_editor(ui, fit, target, shown, &mut released);
        }
        if let Some(offer) = offer.resolution() {
            resolution_editor(ui, &mut edited.resolution, offer);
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
    command_button::<ResetWireConversion>(
        ui,
        commands,
        egui::Button::new("Reset every part to its default"),
    );
}

/// What the wire `wire` goes through, `bridge`: its scenes' inputs, in order, and the button
/// expanding them into nodes of their own.
fn bridge_inspector(
    ui: &mut Ui,
    context: &InspectorContext,
    wire: Wire<AuthoredId>,
    bridge: Bridge,
    widget_renders: &mut WidgetRenders,
    commands: &mut CommandQueue,
) {
    ui.label(format!("Through {}", bridge.label()));
    command_button_with(
        ui,
        commands,
        egui::Button::new("Expand into nodes"),
        graph::ExpandBridge { to: wire.to },
    )
    .on_hover_text("Shows them on the canvas as nodes of their own, the wire going through them.");
    for step in context.document().bridge_nodes(wire.to) {
        owned_inspector(ui, context, step, widget_renders, commands, |_, _| {});
    }
}

/// `read_out`, how a wire reads what it carries as plain numbers, into an input whose values are
/// shown as `shown` says, and whose control shows `shown_range` when it has both ends
/// (`Document::input_shown_range`). Nothing where there is no choice.
fn read_out_editor(
    ui: &mut Ui,
    read_out: &mut ReadOut,
    shown: Shown,
    shown_range: impl FnOnce() -> Option<ValueRange>,
    released: &mut bool,
) {
    if !read_out.has_choice() {
        return;
    }
    match read_out {
        ReadOut::AsIs => {}
        ReadOut::InTimeUnit(unit) => time_unit_editor(ui, "From", unit, released),
        ReadOut::InFrequencyUnit(unit) => variant_dropdown(ui, "From", unit, FrequencyUnit::iter()),
        ReadOut::InAngleUnit(unit) => variant_dropdown(ui, "From", unit, AngleUnit::iter()),
        ReadOut::OfRange(reading) => percentage_editor(ui, reading, shown, shown_range, released),
        ReadOut::ColorAsNumber(reading) => {
            variant_dropdown(ui, "Read as", reading, ColorToNumber::iter())
        }
        ReadOut::Channels(space) => {
            variant_dropdown(ui, "Channels in", space, ColorSpaceId::iter())
        }
    }
}

/// `read_in`, how a wire reads plain numbers as what its input takes. Nothing where there is no
/// choice.
fn read_in_editor(ui: &mut Ui, read_in: &mut ReadIn, released: &mut bool) {
    if !read_in.has_choice() {
        return;
    }
    match read_in {
        ReadIn::AsIs | ReadIn::Whole | ReadIn::Normalized => {}
        ReadIn::InTimeUnit(unit) => time_unit_editor(ui, "Into", unit, released),
        ReadIn::InFrequencyUnit(unit) => variant_dropdown(ui, "Into", unit, FrequencyUnit::iter()),
        ReadIn::InAngleUnit(unit) => variant_dropdown(ui, "Into", unit, AngleUnit::iter()),
        ReadIn::Rounded(rounding) => variant_dropdown(ui, "Rounding", rounding, Rounding::iter()),
        ReadIn::AboveThreshold(TruthThreshold(threshold)) => {
            let threshold =
                NumberWidget::new(&mut threshold.0).speed(DragSpeed::Linear { per_cm: 0.2 });
            labelled_number(ui, "True above", threshold, released);
        }
        ReadIn::Channels(space) => {
            variant_dropdown(ui, "As channels in", space, ColorSpaceId::iter())
        }
        ReadIn::ShownAsColor(reading) => {
            variant_dropdown(ui, "Shown as", reading, RadianceToColor::iter())
        }
    }
}

/// `reading`, a percentage read as is or remapped onto a range, shown as `shown` says.
fn percentage_editor(
    ui: &mut Ui,
    reading: &mut PercentageToNumber,
    shown: Shown,
    shown_range: impl FnOnce() -> Option<ValueRange>,
    released: &mut bool,
) {
    let shown_range = shown_range();
    let current_range = match reading {
        PercentageToNumber::Remap(range) => *range,
        PercentageToNumber::AsIs => shown_range.unwrap_or(ValueRange::new(0.0, 1.0)),
    };
    variant_dropdown(
        ui,
        "Percentage",
        reading,
        [
            PercentageToNumber::AsIs,
            PercentageToNumber::Remap(current_range),
        ],
    );
    if let PercentageToNumber::Remap(range) = reading {
        range_editor(ui, "Onto", range, shown, released);
        // Copied onto the wire when connected, the input's range is not followed after.
        if let Some(shown_range) = shown_range
            && *range != shown_range
        {
            let input_range = range_label(shown_range, shown);
            hint(ui, &format!("The input shows {input_range}."));
            if ui
                .button("Reset to the input's current range")
                .on_hover_text("Copy the range the input shows now onto the wire")
                .clicked()
            {
                *range = shown_range;
                *released = true;
            }
        }
    }
}

/// `unit`, a time's, after `label`, the tempo of beats editable.
fn time_unit_editor(ui: &mut Ui, label: &str, unit: &mut TimeUnit, released: &mut bool) {
    let tempo = match unit {
        TimeUnit::Beats(tempo) => *tempo,
        TimeUnit::Seconds | TimeUnit::Milliseconds | TimeUnit::Minutes => Tempo::DEFAULT,
    };
    variant_dropdown(
        ui,
        label,
        unit,
        [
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

/// `chosen`, where a function the wire carries is baked at, among what `offer` offers.
fn resolution_editor(ui: &mut Ui, chosen: &mut Option<ResolutionSource>, offer: &ResolutionOffer) {
    let label =
        |choice: Option<&ResolutionSource>| capitalized(&resolution_choice_label(choice, offer));
    ui.horizontal(|ui| {
        ui.label("Baked at");
        egui::ComboBox::from_id_salt("resolution")
            .selected_text(label(chosen.as_ref()))
            .show_ui(ui, |ui| {
                for choice in offer.choices() {
                    let selected = choice == *chosen;
                    if ui
                        .selectable_label(selected, label(choice.as_ref()))
                        .clicked()
                        && !selected
                    {
                        *chosen = choice;
                    }
                }
            });
    });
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

/// `fit`, bringing what the wire carries into `target`, its values shown as `shown` says: a
/// remap's range starts as the target's.
fn fit_editor(ui: &mut Ui, fit: &mut Fit, target: &FitTarget, shown: Shown, released: &mut bool) {
    let target_range = target.range();
    let current_range = match *fit {
        Fit::Remap(range) => range,
        Fit::AsIs | Fit::Clamp | Fit::Wrap => target_range.unwrap_or(ValueRange::new(0.0, 1.0)),
    };
    variant_dropdown(
        ui,
        "Out of its range",
        fit,
        Fit::choices_into(target, current_range),
    );
    if let Fit::Remap(range) = fit {
        range_editor(ui, "From", range, shown, released);
        if let Some(target_range) = target_range {
            reset_range_button(ui, range, target_range, shown, released);
        }
    }
}

/// A button setting `range` back to `onto`, a range shown as `shown` says, where it differs: a
/// remap of `onto` onto itself, which leaves each value as it is.
fn reset_range_button(
    ui: &mut Ui,
    range: &mut ValueRange,
    onto: ValueRange,
    shown: Shown,
    released: &mut bool,
) {
    if *range != onto
        && ui
            .button(format!("Reset to {}", range_label(onto, shown)))
            .clicked()
    {
        *range = onto;
        *released = true;
    }
}

fn range_editor(
    ui: &mut Ui,
    label: &str,
    range: &mut ValueRange,
    shown: Shown,
    released: &mut bool,
) {
    ui.horizontal(|ui| {
        ui.label(label);
        range_drags(ui, range, shown, released);
    });
}

/// A dropdown picking one of `options`, told apart by their variant: the
/// option of `current`'s variant is never picked again, so the data
/// `current` holds stays.
fn variant_dropdown<T: Copy + ChoiceLabel>(
    ui: &mut Ui,
    label: &str,
    current: &mut T,
    options: impl IntoIterator<Item = T>,
) {
    ui.horizontal(|ui| {
        ui.label(label);
        egui::ComboBox::from_id_salt(label)
            .selected_text(current.label())
            .show_ui(ui, |ui| {
                for option in options {
                    let selected = discriminant(&option) == discriminant(current);
                    if ui.selectable_label(selected, option.label()).clicked() && !selected {
                        *current = option;
                    }
                }
            });
    });
}
