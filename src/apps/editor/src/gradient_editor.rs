use egui::{Color32, Rect, Vec2};
use variables::prelude::{ColorData, ColorGradient};

const GRADIENT_BAR_HEIGHT: f32 = 30.0;
const SEGMENT_WIDTH: f32 = 20.0;
const MARKER_RADIUS: f32 = 6.0;
const MARKER_HIT_RADIUS: f32 = 10.0;
const MARKER_STRIP_HEIGHT: f32 = 20.0;

/// Internal state stored in egui's IdTypeMap.
#[derive(Clone, Default)]
struct GradientEditorState {
    selected_stop_index: Option<usize>,
    dragging_stop_index: Option<usize>,
    next_stop_id: u64,
    stop_ids: Vec<u64>,
}

pub fn gradient_editor_ui(ui: &mut egui::Ui, gradient: &mut ColorGradient) {
    let id = ui.next_auto_id();
    let mut state: GradientEditorState =
        ui.ctx().data(|data| data.get_temp(id)).unwrap_or_default();

    // Ensure stop_ids are in sync with gradient stops
    sync_stop_ids(&mut state, gradient);

    let bar_rect = draw_gradient_bar(ui, gradient);
    draw_stop_markers(ui, gradient, &mut state, bar_rect);
    handle_add_stop(ui, gradient, &mut state, bar_rect);
    draw_color_picker_for_selected_stop(ui, gradient, &mut state);

    ui.ctx().data_mut(|data| data.insert_temp(id, state));
}

fn draw_gradient_bar(ui: &mut egui::Ui, gradient: &ColorGradient) -> Rect {
    let desired_size = Vec2::new(ui.available_width(), GRADIENT_BAR_HEIGHT);
    let (rect, _response) = ui.allocate_exact_size(desired_size, egui::Sense::click());

    let painter = ui.painter_at(rect);
    let segment_count = ((rect.width() / SEGMENT_WIDTH).ceil() as usize).max(1);

    for i in 0..segment_count {
        let left = rect.left() + i as f32 * SEGMENT_WIDTH;
        let right = (left + SEGMENT_WIDTH).min(rect.right());
        let t = ((left + right) * 0.5 - rect.left()) / rect.width();
        let color = gradient.interpolate_color_at(t);
        let segment_rect = Rect::from_min_max(
            egui::pos2(left, rect.top()),
            egui::pos2(right, rect.bottom()),
        );
        painter.rect_filled(segment_rect, 0.0, color_data_to_color32(color));
    }

    // Outline
    painter.rect_stroke(
        rect,
        0.0,
        egui::Stroke::new(1.0, Color32::from_gray(80)),
        egui::StrokeKind::Outside,
    );

    rect
}

fn draw_stop_markers(
    ui: &mut egui::Ui,
    gradient: &mut ColorGradient,
    state: &mut GradientEditorState,
    bar_rect: Rect,
) {
    let marker_strip_rect = Rect::from_min_size(
        egui::pos2(bar_rect.left(), bar_rect.bottom()),
        Vec2::new(bar_rect.width(), MARKER_STRIP_HEIGHT),
    );
    let (_, response) = ui.allocate_exact_size(marker_strip_rect.size(), egui::Sense::click());
    let painter = ui.painter_at(marker_strip_rect);

    let marker_center_y = marker_strip_rect.top() + MARKER_STRIP_HEIGHT * 0.5;

    // Handle dragging
    if let Some(dragging_index) = state.dragging_stop_index {
        if ui.input(|input| input.pointer.primary_released()) {
            state.dragging_stop_index = None;
        } else if let Some(pointer_pos) = ui.input(|input| input.pointer.latest_pos()) {
            let new_position =
                ((pointer_pos.x - bar_rect.left()) / bar_rect.width()).clamp(0.0, 1.0);
            if let Some(stop) = gradient.stops.get_mut(dragging_index) {
                stop.position = new_position;
            }
            // Re-sort and track the dragged stop by its id
            let dragged_id = state.stop_ids.get(dragging_index).copied();
            sort_stops_and_ids(gradient, &mut state.stop_ids);
            if let Some(dragged_id) = dragged_id {
                state.dragging_stop_index = state.stop_ids.iter().position(|id| *id == dragged_id);
                state.selected_stop_index = state.dragging_stop_index;
            }
        }
    }

    // Draw markers and handle clicks
    for (index, stop) in gradient.stops.iter().enumerate() {
        let marker_x = bar_rect.left() + stop.position * bar_rect.width();
        let marker_center = egui::pos2(marker_x, marker_center_y);

        let is_selected = state.selected_stop_index == Some(index);

        // Draw triangle pointing up
        let triangle_points = [
            egui::pos2(marker_center.x, marker_strip_rect.top()),
            egui::pos2(marker_center.x - MARKER_RADIUS, marker_strip_rect.bottom()),
            egui::pos2(marker_center.x + MARKER_RADIUS, marker_strip_rect.bottom()),
        ];

        let fill_color = color_data_to_color32(stop.color);
        painter.add(egui::Shape::convex_polygon(
            triangle_points.to_vec(),
            fill_color,
            egui::Stroke::new(
                if is_selected { 2.0 } else { 1.0 },
                if is_selected {
                    Color32::WHITE
                } else {
                    Color32::from_gray(180)
                },
            ),
        ));
    }

    // Handle click on markers (select or start drag)
    if response.clicked() || response.drag_started() {
        if let Some(pointer_pos) = ui.input(|input| input.pointer.latest_pos()) {
            let clicked_index =
                find_closest_marker(gradient, bar_rect, pointer_pos, marker_center_y);
            if let Some(index) = clicked_index {
                state.selected_stop_index = Some(index);
                if response.drag_started() {
                    state.dragging_stop_index = Some(index);
                }
            }
        }
    }

    // Handle right-click to remove stop
    if response.secondary_clicked() {
        if let Some(pointer_pos) = ui.input(|input| input.pointer.latest_pos()) {
            let clicked_index =
                find_closest_marker(gradient, bar_rect, pointer_pos, marker_center_y);
            if let Some(index) = clicked_index {
                gradient.remove_stop(index);
                state.stop_ids.remove(index);
                // Fix selected index after removal
                match state.selected_stop_index {
                    Some(selected) if selected == index => {
                        state.selected_stop_index = None;
                    }
                    Some(selected) if selected > index => {
                        state.selected_stop_index = Some(selected - 1);
                    }
                    _ => {}
                }
            }
        }
    }
}

fn handle_add_stop(
    ui: &mut egui::Ui,
    gradient: &mut ColorGradient,
    state: &mut GradientEditorState,
    bar_rect: Rect,
) {
    // Double-click on the gradient bar to add a stop
    if ui.input(|input| {
        input
            .pointer
            .button_double_clicked(egui::PointerButton::Primary)
    }) {
        if let Some(pointer_pos) = ui.input(|input| input.pointer.latest_pos()) {
            if bar_rect.contains(pointer_pos) {
                let position =
                    ((pointer_pos.x - bar_rect.left()) / bar_rect.width()).clamp(0.0, 1.0);
                gradient.insert_stop(position);

                let new_id = state.next_stop_id;
                state.next_stop_id += 1;
                // Find where the new stop ended up after sorting
                // It's the one whose position matches (or is closest to) our insertion position
                let new_index = gradient
                    .stops
                    .iter()
                    .enumerate()
                    .min_by(|(_, a), (_, b)| {
                        (a.position - position)
                            .abs()
                            .partial_cmp(&(b.position - position).abs())
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .map(|(index, _)| index);

                if let Some(index) = new_index {
                    state.stop_ids.insert(index, new_id);
                    state.selected_stop_index = Some(index);
                }
            }
        }
    }
}

fn draw_color_picker_for_selected_stop(
    ui: &mut egui::Ui,
    gradient: &mut ColorGradient,
    state: &mut GradientEditorState,
) {
    if let Some(index) = state.selected_stop_index {
        if let Some(stop) = gradient.stops.get_mut(index) {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(format!("Stop {} (position: {:.2})", index, stop.position));
            });
            let mut color32 = color_data_to_color32(stop.color);
            if ui.color_edit_button_srgba(&mut color32).changed() {
                stop.color = color32_to_color_data(color32);
            }
        } else {
            state.selected_stop_index = None;
        }
    }
}

fn sync_stop_ids(state: &mut GradientEditorState, gradient: &ColorGradient) {
    // If stop count changed externally, reset ids
    if state.stop_ids.len() != gradient.stops.len() {
        state.stop_ids.clear();
        for _ in 0..gradient.stops.len() {
            state.stop_ids.push(state.next_stop_id);
            state.next_stop_id += 1;
        }
        state.selected_stop_index = None;
        state.dragging_stop_index = None;
    }
}

fn sort_stops_and_ids(gradient: &mut ColorGradient, stop_ids: &mut Vec<u64>) {
    // Sort stops and ids together by position
    let mut paired: Vec<(ColorData, f32, u64)> = gradient
        .stops
        .iter()
        .zip(stop_ids.iter())
        .map(|(stop, id)| (stop.color, stop.position, *id))
        .collect();

    paired.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));

    gradient.stops.clear();
    stop_ids.clear();
    for (color, position, id) in paired {
        gradient
            .stops
            .push(variables::prelude::ColorStop { position, color });
        stop_ids.push(id);
    }
}

fn find_closest_marker(
    gradient: &ColorGradient,
    bar_rect: Rect,
    pointer_pos: egui::Pos2,
    marker_center_y: f32,
) -> Option<usize> {
    let mut closest_index = None;
    let mut closest_distance = MARKER_HIT_RADIUS;

    for (index, stop) in gradient.stops.iter().enumerate() {
        let marker_x = bar_rect.left() + stop.position * bar_rect.width();
        let distance = egui::pos2(marker_x, marker_center_y).distance(pointer_pos);
        if distance < closest_distance {
            closest_distance = distance;
            closest_index = Some(index);
        }
    }

    closest_index
}

fn color_data_to_color32(color: ColorData) -> Color32 {
    Color32::from_rgba_unmultiplied(
        (color.r.clamp(0.0, 1.0) * 255.0) as u8,
        (color.g.clamp(0.0, 1.0) * 255.0) as u8,
        (color.b.clamp(0.0, 1.0) * 255.0) as u8,
        (color.a.clamp(0.0, 1.0) * 255.0) as u8,
    )
}

fn color32_to_color_data(color: Color32) -> ColorData {
    ColorData {
        r: color.r() as f32 / 255.0,
        g: color.g() as f32 / 255.0,
        b: color.b() as f32 / 255.0,
        a: color.a() as f32 / 255.0,
    }
}
