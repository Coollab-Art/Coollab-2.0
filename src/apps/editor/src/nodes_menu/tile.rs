//! One entry of the menu: a thumbnail over its name, clickable as a whole,
//! one widget, so no part of it takes the click for itself and it says what
//! it is to AccessKit.

use super::{MenuAction, MenuEntry, Pick};
use crate::widgets::context_menu;
use utils::stable_hash;

pub const TILE_WIDTH: f32 = 120.0;
const THUMBNAIL_SIZE: f32 = TILE_WIDTH;
/// The thumbnail, then a line for the name.
pub const TILE_HEIGHT: f32 = THUMBNAIL_SIZE + 22.0;
const BADGE_RADIUS: f32 = 5.0;

/// `entry`'s tile, and what clicking it, one of its pin buttons or its
/// context menu asks.
pub fn show(ui: &mut egui::Ui, entry: &MenuEntry) -> (egui::Response, Option<MenuAction>) {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(TILE_WIDTH, TILE_HEIGHT), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, entry.tile_name()));
    let thumbnail = egui::Rect::from_min_size(rect.min, egui::Vec2::splat(THUMBNAIL_SIZE));
    paint_thumbnail(ui, thumbnail, entry.tile_name());
    if entry.belongs_to_project {
        let center = thumbnail.right_top() + egui::vec2(-2.0 * BADGE_RADIUS, 2.0 * BADGE_RADIUS);
        let badge = ui.visuals().selection.stroke.color;
        ui.painter().circle_filled(center, BADGE_RADIUS, badge);
    }
    ui.painter().text(
        egui::pos2(rect.center().x, thumbnail.bottom() + 4.0),
        egui::Align2::CENTER_TOP,
        entry.tile_name(),
        egui::TextStyle::Body.resolve(ui.style()),
        ui.visuals().text_color(),
    );
    let mut picked_input = None;
    let choices = entry.pin_choices();
    if !choices.is_empty() {
        let row = egui::Rect::from_min_max(
            egui::pos2(thumbnail.left() + 4.0, thumbnail.bottom() - 24.0),
            thumbnail.right_bottom(),
        );
        // A child: drawn over the tile, it takes no cell of the grid
        // holding it.
        let mut buttons = ui.new_child(egui::UiBuilder::new().max_rect(row));
        buttons.horizontal(|ui| {
            for (input, label) in choices {
                if ui.small_button(label).clicked() {
                    picked_input = Some(input);
                }
            }
        });
    }
    let mut reveal = false;
    if entry.has_file {
        context_menu(&response, |ui| {
            if ui.button("Reveal file").clicked() {
                reveal = true;
                ui.close();
            }
        });
    }
    let action = if reveal && let Pick::Place(placing) = &entry.pick {
        Some(MenuAction::Reveal(placing.clone()))
    } else if picked_input.is_some() {
        entry.action(picked_input)
    } else if response.clicked() {
        entry.action(None)
    } else {
        None
    };
    (response, action)
}

/// The thumbnail of the entry `name` into `rect`: what the menu's tiles and the picks' dropdowns
/// show it by.
pub fn paint_thumbnail(ui: &egui::Ui, rect: egui::Rect, name: &str) {
    // Placeholder until scenes carry real thumbnails (see `Roadmap
    // Dev.md`, "Thumbnails"). The hue is derived from the name so an entry
    // keeps the same swatch between frames and is easy to re-find.
    let hue = stable_hash(name) as f32 / u64::MAX as f32;
    let color = egui::Color32::from(egui::ecolor::Hsva::new(hue, 0.5, 0.35, 1.0));
    ui.painter().rect_filled(rect, rect.width() / 30.0, color);
}
