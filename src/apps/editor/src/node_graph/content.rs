//! How Coollab's UiNodes look on the canvas: which pins they have, their
//! title, and a dropdown per function slot picking the scene it calls.
//!
//! A UiNode's pins are read off the UiNode itself - the interface the payload
//! carries, taken from the same `CallableScene` the compiler places. There is
//! no second description of a UiNode's shape here to drift out of step with
//! it. See `181-Pins Belong to the Node.md`.

use crate::command::commands::Placing;
use crate::command::commands::graph::scenes_fitting;
use crate::command::{CommandQueue, commands};
use crate::document::{Document, GraphNode, NewVersion, NodeId, SceneId, SceneInProject};
use crate::preview_profile::PreviewProfile;
use coollab_scenes::SceneLibrary;
use egui::{Color32, RichText, Stroke, StrokeKind, Ui};
use egui_noodle::{
    ConnectionPolicy, InputId, InputSpec, NodeContent, OutputId, OutputSpec, Wire, WireLine,
};
use slots::{SlotType, TypeKind};
use std::collections::BTreeMap;
use std::time::Duration;
use utils::{DurationSummary, in_milliseconds};

/// The payload is read-only here, as `NodeContent` insists; a body that wants
/// to change something pushes a command, like the canvas does with its
/// events. That is the golden rule (`guidelines/editor.md`) enforced by the
/// type rather than asked for.
pub struct GraphContent<'a> {
    document: &'a Document,
    /// What a function slot's dropdown lists, with the project's scenes.
    library: &'a SceneLibrary,
    /// The scenes whose origin holds a newer version, for the Update button.
    outdated: &'a BTreeMap<SceneId, NewVersion>,
    commands: &'a mut CommandQueue,
    /// What is wrong on each UiNode that has an error, for its badge.
    node_errors: BTreeMap<NodeId, String>,
    /// The UiNodes an error points at while the pointer is on it.
    highlighted: Vec<NodeId>,
    /// What each UiNode's badge reads, while the performance setting is on.
    performance_badges: Option<PerformanceBadges<'a>>,
}

/// What the UiNodes' performance badges read.
#[derive(Clone, Copy)]
pub struct PerformanceBadges<'a> {
    pub profile: &'a PreviewProfile,
    /// The time a frame has on the display: what the badge is a share of.
    pub frame_budget: Duration,
}

impl<'a> GraphContent<'a> {
    pub fn new(
        document: &'a Document,
        library: &'a SceneLibrary,
        outdated: &'a BTreeMap<SceneId, NewVersion>,
        commands: &'a mut CommandQueue,
        node_errors: BTreeMap<NodeId, String>,
        highlighted: Vec<NodeId>,
        performance_badges: Option<PerformanceBadges<'a>>,
    ) -> Self {
        Self {
            document,
            library,
            outdated,
            commands,
            node_errors,
            highlighted,
            performance_badges,
        }
    }
}

impl NodeContent for GraphContent<'_> {
    type Node = GraphNode;
    type Id = NodeId;

    /// A split input's own pin is its rest, which its members' pins override.
    fn inputs(&mut self, node: &GraphNode) -> Vec<InputSpec> {
        node.input_pins()
            .into_iter()
            .map(|pin| InputSpec {
                id: pin.id,
                label: match pin.is_split {
                    true => format!("{} (rest)", pin.label),
                    false => pin.label.clone(),
                },
                color: pin_color_for(&pin.slot_type),
                policy: ConnectionPolicy::Single,
            })
            .collect()
    }

    fn outputs(&mut self, node: &GraphNode) -> Vec<OutputSpec> {
        node.output_pins()
            .into_iter()
            .map(|pin| OutputSpec {
                id: pin.id,
                color: pin_color_for(&pin.slot_type),
                label: pin.label,
            })
            .collect()
    }

    fn title(&mut self, node: &GraphNode) -> String {
        node.name(self.document.callable_scenes())
    }

    /// The title, a badge when something is wrong on the UiNode, a button when
    /// the library has another version of what it runs, and an outline while
    /// an error toast points at it.
    fn header(&mut self, ui: &mut Ui, id: NodeId, node: &GraphNode) {
        let title = self.title(node);
        let scenes = node.scenes();
        let outdated: Vec<SceneId> = scenes
            .iter()
            .copied()
            .filter(|scene| self.outdated.contains_key(scene))
            .collect();
        ui.horizontal(|ui| {
            let title = ui.add(
                egui::Label::new(title)
                    .selectable(false)
                    .sense(egui::Sense::click()),
            );
            if !scenes.is_empty() {
                // One per scene it runs: the one it places, then those picked
                // for its function slots, each named once there are several.
                let named = scenes.len() > 1;
                title.context_menu(|ui| {
                    for scene in scenes {
                        let in_project = self.document.scene(scene);
                        let mut follows = in_project.is_some_and(SceneInProject::follows_origin);
                        let label = match (named, in_project) {
                            (true, Some(in_project)) => {
                                format!("Follow what {} came from", in_project.name())
                            }
                            (true, None) | (false, _) => "Follow what it came from".to_owned(),
                        };
                        if ui
                            .checkbox(&mut follows, label)
                            .on_hover_text(
                                "Take each newer version of its file or library entry at once",
                            )
                            .changed()
                        {
                            self.commands
                                .push(commands::scene::SetFollowsOrigin { scene, follows });
                            ui.close();
                        }
                    }
                });
            }
            if let Some(what) = self.node_errors.get(&id) {
                ui.add(
                    egui::Label::new(RichText::new("⚠").color(ui.visuals().error_fg_color))
                        .selectable(false),
                )
                .on_hover_text(what.as_str());
            }
            if let Some(badges) = &self.performance_badges
                && let Some(timing) = badges.profile.node_timing(id.authored_id())
            {
                show_performance_badge(ui, timing, badges.frame_budget);
            }
            if !outdated.is_empty()
                && ui
                    .small_button("Update")
                    .on_hover_text("What this node came from has a newer version: use it")
                    .clicked()
            {
                for scene in outdated {
                    self.commands
                        .push(commands::scene::UpdateFromOrigin { scene });
                }
            }
        });
        if self.highlighted.contains(&id) {
            ui.painter().rect_stroke(
                ui.max_rect().expand(6.0),
                4.0,
                Stroke::new(3.0, ui.visuals().warn_fg_color),
                StrokeKind::Outside,
            );
        }
    }

    /// A dropdown per function slot of its scene, listing the scenes that
    /// fit it: picking one issues `graph.pick_scene`. Built here until the
    /// Inspector shows a UiNode's inputs.
    fn body(&mut self, ui: &mut Ui, id: NodeId, node: &GraphNode) {
        for slot in node.function_slots() {
            let picked = node.picks().get(&slot.id).copied();
            let shown = match picked {
                None => "(none)".to_owned(),
                Some(scene) => self
                    .document
                    .scene(scene)
                    .map_or_else(|| "(gone)".to_owned(), |scene| scene.name().to_owned()),
            };
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(slot.label()).selectable(false));
                egui::ComboBox::from_id_salt((id, slot.id.as_str()))
                    .selected_text(shown)
                    .show_ui(ui, |ui| {
                        let fitting = scenes_fitting(self.document, self.library, node, slot);
                        if fitting.is_empty() {
                            ui.add(egui::Label::new("No scene fits").selectable(false));
                        }
                        for (name, placing) in fitting {
                            let is_picked = matches!(
                                placing,
                                Placing::Scene(placed) if Some(placed) == picked
                            );
                            if ui.selectable_label(is_picked, name).clicked() {
                                self.commands.push(commands::graph::PickScene {
                                    node: id,
                                    slot: slot.id.to_string(),
                                    scene: placing,
                                });
                            }
                        }
                    });
            });
        }
    }

    /// A wire applying the UiNode it feeds to every row of what it carries
    /// is drawn double.
    fn wire_line(&mut self, wire: &Wire<NodeId>) -> WireLine {
        let reads_rows = self
            .document
            .node(wire.to.node)
            .is_some_and(|node| node.payload.reads_rows(wire.to.input));
        match reads_rows {
            true => WireLine::Double,
            false => WireLine::Single,
        }
    }

    /// A UiNode dropped on a wire takes the wire into its image input and hands
    /// its image on. A UiNode with no image input cannot sit on a wire.
    fn splice_pins(&mut self, node: &GraphNode) -> Option<(InputId, OutputId)> {
        Some((node.primary_image_input()?, node.image_output()?))
    }
}

const IMAGE_PIN_COLOR: Color32 = Color32::from_rgb(0xb0, 0x00, 0xb0);
const NUMBER_PIN_COLOR: Color32 = Color32::from_rgb(0xb0, 0x00, 0x00);
const BOOL_PIN_COLOR: Color32 = Color32::from_rgb(0x00, 0xb0, 0x00);
const INTEGER_PIN_COLOR: Color32 = Color32::from_rgb(0xb0, 0x70, 0x00);
const VECTOR2_PIN_COLOR: Color32 = Color32::from_rgb(0x00, 0x70, 0xb0);
const COLOR_PIN_COLOR: Color32 = Color32::from_rgb(0xff, 0xa5, 0x00);
const OTHER_PIN_COLOR: Color32 = Color32::from_rgb(0xb0, 0xb0, 0xb0);

/// Keyed on the slot type, so it colours any UiNode's pins and not just an
/// ISF's: an image of any kind, else a single value by its kind. A bound
/// catch-all rather than an exhaustive list: most kinds have no colour of
/// their own yet, and every one of them would land on the same arm.
fn pin_color_for(slot_type: &SlotType) -> Color32 {
    if slot_type.is_image() {
        return IMAGE_PIN_COLOR;
    }
    let Some(kind) = slot_type.single_kind() else {
        return OTHER_PIN_COLOR;
    };
    match kind {
        TypeKind::Number => NUMBER_PIN_COLOR,
        TypeKind::Bool => BOOL_PIN_COLOR,
        TypeKind::Integer => INTEGER_PIN_COLOR,
        TypeKind::Vector2 => VECTOR2_PIN_COLOR,
        TypeKind::Color => COLOR_PIN_COLOR,
        _ => OTHER_PIN_COLOR,
    }
}

/// "4.0 ms - 25%": the UiNode's typical time, and its share of a frame. A UiNode
/// whose slow frames take more than twice its typical one, and noticeably
/// longer, gets a mark, and says how slow.
fn show_performance_badge(ui: &mut Ui, timing: DurationSummary, frame_budget: Duration) {
    let budget_in_milliseconds = in_milliseconds(frame_budget);
    let share = |milliseconds: f64| milliseconds / budget_in_milliseconds * 100.0;
    let typical = timing.median_in_milliseconds;
    let slow = timing.p95_in_milliseconds;
    // A UiNode served from the cache takes next to nothing: its jitter is no
    // irregularity worth a mark.
    let is_irregular = slow > 2.0 * typical && slow - typical > 0.1;
    let text = format!(
        "{typical:.1} ms - {:.0}%{}",
        share(typical),
        if is_irregular { " !" } else { "" }
    );
    let color = if share(typical) >= 100.0 {
        ui.visuals().error_fg_color
    } else {
        ui.visuals().weak_text_color()
    };
    let badge =
        ui.add(egui::Label::new(RichText::new(text).small().color(color)).selectable(false));
    badge.on_hover_ui(|ui| {
        let mut hover = format!(
            "Typically {typical:.1} ms of the {budget_in_milliseconds:.1} ms a frame has on this display."
        );
        if is_irregular {
            hover += &format!(" Sometimes up to {slow:.1} ms - {:.0}%.", share(slow));
        }
        ui.label(hover);
    });
}
