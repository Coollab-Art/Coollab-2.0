//! One entry of the menu: a thumbnail over its name, clickable as a whole,
//! one widget, so no part of it takes the click for itself and it says what
//! it is to AccessKit.

use super::{MenuAction, MenuEntry};
use slots::SlotId;

pub const TILE_WIDTH: f32 = 120.0;
const THUMBNAIL_SIZE: f32 = TILE_WIDTH;
/// The thumbnail, then a line for the name.
pub const TILE_HEIGHT: f32 = THUMBNAIL_SIZE + 22.0;
const BADGE_RADIUS: f32 = 5.0;

/// A tile drawn, and what was done on it.
pub struct Tile {
    pub response: egui::Response,
    /// The pin button clicked, when the entry offers several inputs.
    picked_input: Option<SlotId>,
    reveal: bool,
}

impl Tile {
    /// `entry`'s tile; `greyed` for one that doesn't fit, which can't be
    /// picked.
    pub fn show(ui: &mut egui::Ui, entry: &MenuEntry, greyed: bool) -> Self {
        let sense = match greyed {
            true => egui::Sense::hover(),
            false => egui::Sense::click(),
        };
        let (rect, response) = ui.allocate_exact_size(egui::vec2(TILE_WIDTH, TILE_HEIGHT), sense);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, !greyed, &entry.name)
        });
        let thumbnail = egui::Rect::from_min_size(rect.min, egui::Vec2::splat(THUMBNAIL_SIZE));
        // Placeholder until scenes carry real thumbnails (see `Roadmap
        // Dev.md`, "Generate node thumbnails"). The hue is derived from the
        // name so an entry keeps the same swatch between frames and is easy to
        // re-find.
        let hue = utils::stable_hash(&entry.name) as f32 / u64::MAX as f32;
        let mut color = egui::Color32::from(egui::ecolor::Hsva::new(hue, 0.5, 0.35, 1.0));
        if greyed {
            color = color.gamma_multiply(0.35);
        }
        ui.painter().rect_filled(thumbnail, 4.0, color);
        if entry.is_the_project_s {
            let center =
                thumbnail.right_top() + egui::vec2(-2.0 * BADGE_RADIUS, 2.0 * BADGE_RADIUS);
            let badge = ui.visuals().selection.stroke.color;
            ui.painter().circle_filled(center, BADGE_RADIUS, badge);
        }
        let text_color = match greyed {
            true => ui.visuals().weak_text_color(),
            false => ui.visuals().text_color(),
        };
        ui.painter().text(
            egui::pos2(rect.center().x, thumbnail.bottom() + 4.0),
            egui::Align2::CENTER_TOP,
            &entry.name,
            egui::TextStyle::Body.resolve(ui.style()),
            text_color,
        );
        let mut picked_input = None;
        let choices = entry.pin_choices();
        if !greyed && !choices.is_empty() {
            let row = egui::Rect::from_min_max(
                egui::pos2(thumbnail.left() + 4.0, thumbnail.bottom() - 24.0),
                thumbnail.right_bottom(),
            );
            ui.scope_builder(egui::UiBuilder::new().max_rect(row), |ui| {
                ui.horizontal(|ui| {
                    for (input, label) in choices {
                        if ui.small_button(label).clicked() {
                            picked_input = Some(input);
                        }
                    }
                });
            });
        }
        let mut reveal = false;
        if entry.has_file {
            response.context_menu(|ui| {
                if ui.button("Reveal file").clicked() {
                    reveal = true;
                    ui.close();
                }
            });
        }
        Self {
            response,
            picked_input,
            reveal,
        }
    }

    /// What clicking it, one of its pin buttons, or its context menu asks.
    pub fn action(&self, entry: &MenuEntry) -> Option<MenuAction> {
        if self.reveal {
            return Some(MenuAction::Reveal(entry.placing.clone()));
        }
        if let Some(input) = &self.picked_input {
            return Some(MenuAction::Place {
                placing: entry.placing.clone(),
                input: Some(input.clone()),
            });
        }
        self.response.clicked().then(|| MenuAction::Place {
            placing: entry.placing.clone(),
            input: None,
        })
    }
}
