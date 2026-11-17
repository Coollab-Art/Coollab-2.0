//! How Coollab's nodes look on the canvas: which pins they have, and their
//! title.
//!
//! A node's pins are read off the node itself - the interface the payload
//! carries, taken from the same `CallableScene` the compiler places. There is
//! no second description of a node's shape here to drift out of step with
//! it. See `181-Pins Belong to the Node.md`.

use crate::command::{CommandQueue, commands};
use crate::document::{
    Document, GraphNode, NewVersion, NodeId, SceneId, SceneInProject, input_id, output_id,
};
use crate::preview_profile::PreviewProfile;
use egui::{Color32, RichText, Stroke, StrokeKind, Ui};
use egui_noodle::{ConnectionPolicy, InputId, InputSpec, NodeContent, OutputId, OutputSpec};
use runtime::operations::prelude::DataType;
use std::collections::BTreeMap;
use std::time::Duration;
use utils::{DurationSummary, in_milliseconds};

/// The payload is read-only here, as `NodeContent` insists; a body that wants
/// to change something pushes a command, like the canvas does with its
/// events. That is the golden rule (`guidelines/editor.md`) enforced by the
/// type rather than asked for.
pub struct GraphContent<'a> {
    document: &'a Document,
    /// The scenes whose origin holds a newer version, for the Update button.
    outdated: &'a BTreeMap<SceneId, NewVersion>,
    commands: &'a mut CommandQueue,
    /// What is wrong on each node that has an error, for its badge.
    node_errors: BTreeMap<NodeId, String>,
    /// The nodes an error points at while the pointer is on it.
    highlighted: Vec<NodeId>,
    /// What each node's badge reads, while the performance setting is on.
    performance_badges: Option<PerformanceBadges<'a>>,
}

/// What the nodes' performance badges read.
#[derive(Clone, Copy)]
pub struct PerformanceBadges<'a> {
    pub profile: &'a PreviewProfile,
    /// The time a frame has on the display: what the badge is a share of.
    pub frame_budget: Duration,
}

impl<'a> GraphContent<'a> {
    pub fn new(
        document: &'a Document,
        outdated: &'a BTreeMap<SceneId, NewVersion>,
        commands: &'a mut CommandQueue,
        node_errors: BTreeMap<NodeId, String>,
        highlighted: Vec<NodeId>,
        performance_badges: Option<PerformanceBadges<'a>>,
    ) -> Self {
        Self {
            document,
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

    fn inputs(&mut self, node: &GraphNode) -> Vec<InputSpec> {
        node.input_pins()
            .map(|pin| InputSpec {
                id: input_id(pin.contract.id.as_str()),
                label: pin.label().to_owned(),
                color: pin_color_for(&DataType::Slot(pin.contract.slot_type.clone())),
                policy: ConnectionPolicy::Single,
            })
            .collect()
    }

    fn outputs(&mut self, node: &GraphNode) -> Vec<OutputSpec> {
        node.output_pins()
            .map(|output| OutputSpec {
                id: output_id(output.contract.id.as_str()),
                label: output
                    .label
                    .clone()
                    .unwrap_or_else(|| output.contract.id.to_string()),
                color: pin_color_for(&DataType::Slot(output.contract.slot_type.clone())),
            })
            .collect()
    }

    fn title(&mut self, node: &GraphNode) -> String {
        node.name(self.document.callable_scenes())
    }

    /// The title, a badge when something is wrong on the node, a button when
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
                title.context_menu(|ui| {
                    for scene in scenes {
                        let mut follows = self
                            .document
                            .scene(scene)
                            .is_some_and(SceneInProject::follows_origin);
                        if ui
                            .checkbox(&mut follows, "Follow what it came from")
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

    /// A node dropped on a wire takes the wire into its image input and hands
    /// its image on. A node with no image input cannot sit on a wire.
    fn splice_pins(&mut self, node: &GraphNode) -> Option<(InputId, OutputId)> {
        Some((node.first_image_input()?, node.image_output()?))
    }
}

const IMAGE_PIN_COLOR: Color32 = Color32::from_rgb(0xb0, 0x00, 0xb0);
const FLOAT_PIN_COLOR: Color32 = Color32::from_rgb(0xb0, 0x00, 0x00);
const BOOL_PIN_COLOR: Color32 = Color32::from_rgb(0x00, 0xb0, 0x00);
const INT_PIN_COLOR: Color32 = Color32::from_rgb(0xb0, 0x70, 0x00);
const VEC2_PIN_COLOR: Color32 = Color32::from_rgb(0x00, 0x70, 0xb0);
const COLOR_PIN_COLOR: Color32 = Color32::from_rgb(0xff, 0xa5, 0x00);
const OTHER_PIN_COLOR: Color32 = Color32::from_rgb(0xb0, 0xb0, 0xb0);

/// Keyed on the data type, so it colours any node's pins and not just an ISF's.
/// A bound catch-all rather than an exhaustive list: `DataType` has a long tail
/// of types no pin the user can see carries yet, and every one of them would
/// land on the same arm.
fn pin_color_for(data_type: &DataType) -> Color32 {
    match data_type.clone() {
        DataType::IMAGE => IMAGE_PIN_COLOR,
        DataType::NUMBER => FLOAT_PIN_COLOR,
        DataType::BOOL => BOOL_PIN_COLOR,
        DataType::INTEGER => INT_PIN_COLOR,
        DataType::VECTOR2 => VEC2_PIN_COLOR,
        DataType::COLOR => COLOR_PIN_COLOR,
        _ => OTHER_PIN_COLOR,
    }
}

/// "4.0 ms - 25%": the node's typical time, and its share of a frame. A node
/// whose slow frames take more than twice its typical one, and noticeably
/// longer, gets a mark, and says how slow.
fn show_performance_badge(ui: &mut Ui, timing: DurationSummary, frame_budget: Duration) {
    let budget_in_milliseconds = in_milliseconds(frame_budget);
    let share = |milliseconds: f64| milliseconds / budget_in_milliseconds * 100.0;
    let typical = timing.median_in_milliseconds;
    let slow = timing.p95_in_milliseconds;
    // A node served from the cache takes next to nothing: its jitter is no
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
