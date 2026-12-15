use super::value_widgets::soft_range_ends;
use crate::command::commands::{graph, history};
use crate::command::{CoalesceKey, CommandQueue};
use crate::document::{NodeId, ProjectedNode, own_value_input};
use crate::number_widget::{NumberWidget, Shown, gesture_ended};
use egui::{RichText, Ui};
use slots::{Domain, DragSpeed, EditingSpec, Scale, SoftRange, Step};
use utils::FloatBits;

/// How the value of a Value UiNode, or an Input's default, is edited, with
/// `graph.set_editing_spec`, coalesced while dragged: the soft range its
/// control spans, each end dragged or infinite; its scale and drag speed,
/// the speed decided for it shown while it declares none; its step and
/// decimals. Nothing for a type no number widget edits.
pub(super) fn editing_spec_editor(
    ui: &mut Ui,
    id: NodeId,
    node: &ProjectedNode,
    spec: &EditingSpec,
    commands: &mut CommandQueue,
) {
    let Some((value, _)) = node.input_values().own_value() else {
        return;
    };
    let Some(components) = value.numeric_components() else {
        return;
    };
    let domain = (node.derived().scene_input(own_value_input()))
        .and_then(|input| input.domain(node.derived().dimension()));
    let shown = Shown::of(Some(value.value_type()));
    let mut released = false;
    let mut edited = spec.clone();
    egui::Grid::new(("inspector_editing_spec", id))
        .num_columns(2)
        .show(ui, |ui| {
            ui.label("Scale");
            ui.horizontal(|ui| scale_row(ui, &mut edited.scale, &mut released));
            ui.end_row();

            // Read once the scale is chosen, which its unit follows.
            let speed = edited.drag_speed(domain.as_ref(), value.value_type());
            ui.label("Range");
            ui.horizontal(|ui| {
                // An end made finite starts at the value.
                let value_now = components.first().copied().unwrap_or(0.0);
                soft_range_ends(
                    ui,
                    &mut edited.soft_range,
                    speed,
                    shown,
                    value_now,
                    &mut released,
                );
            });
            ui.end_row();

            ui.label("Drag speed");
            ui.horizontal(|ui| drag_speed_row(ui, &mut edited.scale, speed, &mut released));
            ui.end_row();

            ui.label("Step");
            let first_step =
                first_step_size(&edited.soft_range, value.integer_components().is_some());
            ui.horizontal(|ui| step_row(ui, &mut edited.step, first_step, shown, &mut released));
            ui.end_row();

            ui.label("Decimals");
            ui.horizontal(|ui| decimals_row(ui, &mut edited.precision, &mut released));
            ui.end_row();
        });
    if edited != *spec {
        commands.push(graph::SetEditingSpec {
            node: id,
            editing_spec: edited,
        });
    }
    if released {
        commands.push(history::EndEntry {
            key: CoalesceKey::EditingSpec(id),
        });
    }
}

/// Linear or logarithmic: a switch drops the speed declared in the other's unit.
fn scale_row(ui: &mut Ui, scale: &mut Scale, released: &mut bool) {
    let logarithmic = matches!(scale, Scale::Logarithmic { .. });
    if ui.selectable_label(!logarithmic, "Linear").clicked() && logarithmic {
        *scale = Scale::Linear { drag_speed: None };
        *released = true;
    }
    if ui.selectable_label(logarithmic, "Logarithmic").clicked() && !logarithmic {
        *scale = Scale::Logarithmic {
            drag_log_speed: None,
        };
        *released = true;
    }
}

/// The speed `scale` declares, in its unit, or the one `decided` for it
/// while it declares none.
fn drag_speed_row(ui: &mut Ui, scale: &mut Scale, decided: DragSpeed, released: &mut bool) {
    let (declared, unit) = match scale {
        Scale::Linear { drag_speed } => (drag_speed, " per cm"),
        Scale::Logarithmic { drag_log_speed } => (drag_log_speed, " decades per cm"),
    };
    let decided = decided.per_cm();
    match declared {
        Some(FloatBits(speed)) => {
            let response = ui.add(
                NumberWidget::new(speed)
                    .speed(DragSpeed::DEFAULT_LOGARITHMIC)
                    .domain(Some(Domain::POSITIVE))
                    .suffix(unit)
                    .width(120.0),
            );
            *released |= gesture_ended(&response);
            if ui.small_button("Reset").clicked() {
                *declared = None;
                *released = true;
            }
        }
        None => {
            ui.label(RichText::new(format!("{decided:.3}{unit}")).weak())
                .on_hover_text("Decided from its range or its type: set it to change it");
            if ui.small_button("Set").clicked() {
                *declared = Some(FloatBits(decided));
                *released = true;
            }
        }
    }
}

/// Whether a drag snaps to a grid, and the grid's size and origin, shown as the value is; a
/// grid turned on starts at `first_size`.
fn step_row(
    ui: &mut Ui,
    step: &mut Option<Step>,
    first_size: f64,
    shown: Shown,
    released: &mut bool,
) {
    let mut stepped = step.is_some();
    if ui.checkbox(&mut stepped, "").changed() {
        *step = stepped
            .then(|| Step::new(first_size, 0.0))
            .and_then(Result::ok);
        *released = true;
    }
    let Some(current) = step else {
        return;
    };
    let (mut size, mut origin) = (current.size(), current.origin());
    let size_response = ui.add(
        NumberWidget::new(&mut size)
            .speed(DragSpeed::DEFAULT_LOGARITHMIC)
            .domain(Some(Domain::POSITIVE))
            .shown(shown)
            .width(72.0),
    );
    ui.label("from");
    let origin_response = ui.add(NumberWidget::new(&mut origin).shown(shown).width(72.0));
    if let Ok(changed) = Step::new(size, origin) {
        *current = changed;
    }
    *released |= gesture_ended(&size_response) || gesture_ended(&origin_response);
}

/// The size a grid turned on starts at: the power of ten closest to a hundredth of the soft
/// range (1% of a percentage's), 0.1 for a range with an infinite end; never below 1 for an
/// integer.
fn first_step_size(soft_range: &SoftRange, integer: bool) -> f64 {
    let size = match soft_range.both_ends() {
        Some(range) if range.max.0 > range.min.0 => {
            10_f64.powf(((range.max.0 - range.min.0) / 100.0).log10().round())
        }
        _ => 0.1,
    };
    if integer { size.max(1.0) } else { size }
}

/// Whether the value shows a fixed number of decimals, and how many.
fn decimals_row(ui: &mut Ui, precision: &mut Option<u8>, released: &mut bool) {
    let mut fixed = precision.is_some();
    if ui.checkbox(&mut fixed, "").changed() {
        *precision = fixed.then_some(2);
        *released = true;
    }
    if let Some(decimals) = precision {
        #[expect(clippy::unwrap_used, reason = "two finite ends in order")]
        let at_most = Domain::inclusive(0.0, f64::from(EditingSpec::MAX_PRECISION)).unwrap();
        let response = ui.add(
            NumberWidget::new(decimals)
                .domain(Some(at_most))
                .width(48.0),
        );
        *released |= gesture_ended(&response);
    }
}
