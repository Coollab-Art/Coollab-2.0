use crate::command::{CommandQueue, commands};
use crate::document::NodeId;
use crate::nodes_menu::nodes_menu;
use compiler_frontend::nodeslib::{NodeDefinition, NodeDefinitionId, NodesLibrary};
use egui::{Color32, Ui};

/// Palette used for switcher card accents. Borrowed from the Dioxus editor's
/// `graph.rs` node-color list so the two editors feel consistent.
const CARD_COLORS: &[Color32] = &[
    Color32::from_rgb(0x4a, 0x9e, 0xff),
    Color32::from_rgb(0xff, 0x9f, 0x43),
    Color32::from_rgb(0xee, 0x5a, 0x24),
    Color32::from_rgb(0x10, 0xac, 0x84),
    Color32::from_rgb(0x6c, 0x5c, 0xe7),
    Color32::from_rgb(0xfd, 0x79, 0xa8),
    Color32::from_rgb(0x00, 0xce, 0xc9),
    Color32::from_rgb(0xe1, 0x70, 0x55),
    Color32::from_rgb(0x09, 0x84, 0xe3),
    Color32::from_rgb(0xd6, 0x30, 0x31),
];

#[derive(Clone, Debug, Default)]
pub struct SwitcherNode {
    /// Which card is lit. Authored state, and also what the editor writes into
    /// the switcher's `active_scene` variable - see `commands::switcher::SetActiveCard`.
    pub active_index: usize,
    pub cards: Vec<SwitcherCard>,
    /// What the switcher crossfades with. `None` cuts.
    pub transition: Option<NodeDefinitionId>,
}

impl SwitcherNode {
    pub fn new() -> Self {
        Self::default()
    }

    /// The scenes, in card order - what `NodeConfig::Switcher` is built from.
    pub fn scenes(&self) -> Vec<NodeDefinitionId> {
        self.cards
            .iter()
            .map(|card| card.definition.clone())
            .collect()
    }
}

#[derive(Clone)]
pub struct SwitcherCard {
    /// The scene this card shows. A whole node, because a node is the currency
    /// everything is expressed in: a user-authored graph becomes a node too.
    pub definition: NodeDefinitionId,
    pub accent_color: Color32,
    /// `None` renders a solid-fill placeholder - real thumbnails will come when
    /// we hook this node up to the rendering pipeline.
    // TODO(Editor) render live previews here once the graph is wired to the runtime.
    pub thumbnail: Option<egui::TextureHandle>,
}

impl SwitcherCard {
    /// A card at this position in the row, with the accent the position gets.
    pub fn new(definition: NodeDefinitionId, index: usize) -> Self {
        Self {
            definition,
            accent_color: CARD_COLORS[index % CARD_COLORS.len()],
            thumbnail: None,
        }
    }
}

// By hand: `TextureHandle` has no `Debug`, and the id is all a reader wants.
impl std::fmt::Debug for SwitcherCard {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SwitcherCard")
            .field("definition", &self.definition)
            .field("accent_color", &self.accent_color)
            .field(
                "thumbnail",
                &self.thumbnail.as_ref().map(|texture| texture.id()),
            )
            .finish()
    }
}

/// Draws the card row. The switcher is read-only here: a click or a pick
/// pushes a command, which the app runs once the frame is built.
pub(super) fn draw_switcher_body(
    ui: &mut Ui,
    switcher: &SwitcherNode,
    node_id: NodeId,
    library: &NodesLibrary,
    commands: &mut CommandQueue,
) {
    // Graph-space sizes; the canvas lays node content out at the zoom when
    // zoomed in, so they are scaled to match.
    let scale = egui_noodle::content_scale(ui);
    let card_size = 80.0 * scale;
    let plus_size = 32.0 * scale;

    // Row of cards. When empty, reserve a card-sized slot so the body still
    // has meaningful height (and the + button has something to anchor to).
    // The outer row is given a hover sense so we can reliably detect the
    // pointer being over it (transform-aware, which a raw
    // `ui.rect_contains_pointer` on the canvas's transformed sublayer is not).
    let row = ui.scope_builder(egui::UiBuilder::new().sense(egui::Sense::hover()), |ui| {
        ui.horizontal(|ui| {
            for (index, card) in switcher.cards.iter().enumerate() {
                if draw_switcher_card(ui, card, index == switcher.active_index) {
                    commands.push(commands::switcher::SetActiveCard {
                        node: node_id,
                        index,
                    });
                }
            }
            if switcher.cards.is_empty() {
                ui.allocate_exact_size(egui::vec2(card_size, card_size), egui::Sense::hover());
            }
        });
    });
    let body_rect = row.response.rect;

    // Visibility: always when empty, otherwise only while the pointer is over
    // the card row (or over the + button so it doesn't flicker out as the
    // cursor reaches it).
    let show_plus = switcher.cards.is_empty() || row.response.hovered();

    // + button overlaid on the right of the row (floating - no layout reservation).
    let plus_rect = egui::Rect::from_center_size(
        egui::pos2(
            body_rect.max.x - plus_size / 2.0 - 4.0 * scale,
            body_rect.center().y,
        ),
        egui::vec2(plus_size, plus_size),
    );
    let plus_id = ui.id().with(("switcher_plus", node_id));
    let plus_response = ui.interact(plus_rect, plus_id, egui::Sense::click());
    // Painted rather than a `Button`, so it says what it is itself - to a
    // screen reader, and to `window.click`. So does each card (`draw_switcher_card`).
    plus_response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Add a scene"));

    // Keep the button visible while the cursor is on it, even if the + sits
    // slightly outside `body_rect`.
    let show_plus = show_plus || plus_response.hovered();

    if show_plus {
        let bg = if plus_response.hovered() {
            Color32::from_rgb(90, 90, 90)
        } else {
            Color32::from_rgb(60, 60, 60)
        };
        let painter = ui.painter();
        painter.rect_filled(plus_rect, 6.0 * scale, bg);
        painter.text(
            plus_rect.center(),
            egui::Align2::CENTER_CENTER,
            "+",
            egui::FontId::proportional(22.0 * scale),
            Color32::WHITE,
        );
    }

    // Popup: `Popup::from_toggle_button_response` handles open-on-click,
    // close-on-click-outside, and Escape automatically. We only need to close
    // it ourselves after a node is picked.
    //
    // The anchor has to be converted out of the canvas's transformed sublayer:
    // popups open on their own, untransformed layer, so an anchor rect left in
    // local coordinates leaves the popup (and its scroll bar) parked in world
    // space while the node pans and zooms away from it. See
    // `172-Editor UI Libraries.md` for why the anchor is corrected rather than
    // the popup being centred on screen.
    let to_global = ui
        .ctx()
        .layer_transform_to_global(ui.layer_id())
        .unwrap_or_default();
    let popup_id = ui.id().with(("switcher_add_menu", node_id));
    egui::Popup::from_toggle_button_response(&plus_response)
        .id(popup_id)
        .anchor(to_global * plus_rect)
        .show(|ui| {
            if let Some(definition) = nodes_menu(ui, library, NodeDefinition::is_scene) {
                commands.push(commands::switcher::AddCard {
                    node: node_id,
                    definition,
                });
                egui::Popup::close_id(ui.ctx(), popup_id);
            }
        });

    draw_transition_slot(ui, switcher, node_id, library, commands);
}

/// The one transition the switcher crossfades every switch with. A slot rather
/// than a card: it is not one of the things being switched between, and there
/// is only ever one.
fn draw_transition_slot(
    ui: &mut Ui,
    switcher: &SwitcherNode,
    node_id: NodeId,
    library: &NodesLibrary,
    commands: &mut CommandQueue,
) {
    let scale = egui_noodle::content_scale(ui);
    let label = match &switcher.transition {
        Some(transition) => format!("Transition: {}", transition.name),
        None => "Transition: cut".to_owned(),
    };
    let response = ui.add(
        egui::Button::new(egui::RichText::new(label).size(11.0 * scale))
            .min_size(egui::vec2(0.0, 18.0 * scale)),
    );

    let to_global = ui
        .ctx()
        .layer_transform_to_global(ui.layer_id())
        .unwrap_or_default();
    let popup_id = ui.id().with(("switcher_transition_menu", node_id));
    egui::Popup::from_toggle_button_response(&response)
        .id(popup_id)
        .anchor(to_global * response.rect)
        .show(|ui| {
            if ui.button("Cut (no transition)").clicked() {
                commands.push(commands::switcher::SetTransition {
                    node: node_id,
                    definition: None,
                });
                egui::Popup::close_id(ui.ctx(), popup_id);
            }
            if let Some(definition) = nodes_menu(ui, library, NodeDefinition::is_transition) {
                commands.push(commands::switcher::SetTransition {
                    node: node_id,
                    definition: Some(definition),
                });
                egui::Popup::close_id(ui.ctx(), popup_id);
            }
        });
}

/// Draws one card; whether it was clicked.
fn draw_switcher_card(ui: &mut Ui, card: &SwitcherCard, is_active: bool) -> bool {
    let scale = egui_noodle::content_scale(ui);
    let card_size = 80.0 * scale;
    let header_height = 14.0 * scale;

    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(card_size, card_size), egui::Sense::click());
    // Painted, so it says what it is itself, as the `+` does.
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Button,
            true,
            is_active,
            &card.definition.name,
        )
    });

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0 * scale, Color32::from_rgb(30, 30, 30));

    let header_rect = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), header_height));
    painter.rect_filled(header_rect, 4.0 * scale, card.accent_color);

    let thumb_rect =
        egui::Rect::from_min_max(egui::pos2(rect.min.x, rect.min.y + header_height), rect.max);
    match &card.thumbnail {
        Some(texture) => {
            let image = egui::Image::from_texture((texture.id(), texture.size_vec2()));
            image.paint_at(ui, thumb_rect);
        }
        None => {
            painter.rect_filled(thumb_rect, 0.0, card.accent_color.gamma_multiply(0.25));
        }
    }

    painter.text(
        rect.center_bottom() - egui::vec2(0.0, 4.0 * scale),
        egui::Align2::CENTER_BOTTOM,
        &card.definition.name,
        egui::FontId::proportional(11.0 * scale),
        Color32::WHITE,
    );

    if is_active {
        painter.rect_stroke(
            rect,
            4.0 * scale,
            egui::Stroke::new(2.0 * scale, Color32::WHITE),
            egui::StrokeKind::Inside,
        );
    }

    response.clicked()
}
