//! How Coollab's nodes look on the canvas: which pins they have, their title,
//! and the switcher's card-row body.
//!
//! A node's pins are read off the node itself - the instance the payload
//! carries, built by the same `instantiate` the compiler is fed. There is no
//! second description of a node's shape here to drift out of step with it, and
//! nothing asks a *definition* for pins: a switcher's depend on whether it has
//! a transition. See `179-Nodes Library Prototypes.md` and
//! `181-Pins Belong to the Node.md`.

use super::switcher::draw_switcher_body;
use crate::command::{CommandQueue, commands};
use crate::document::{
    AuthoredNode, Document, GraphNode, NewVersion, NodeId, SceneId, SceneInProject, input_id, output_id,
};
use coollab_scenes::SceneLibrary;
use egui::{Color32, RichText, Stroke, StrokeKind, Ui};
use egui_noodle::{ConnectionPolicy, InputId, InputSpec, NodeContent, OutputId, OutputSpec};
use runtime::operations::prelude::DataType;
use std::collections::BTreeMap;

/// The payload is read-only here, as `NodeContent` insists; a body that wants
/// to change something pushes a command, like the canvas does with its
/// events. That is the golden rule (`guidelines/editor.md`) enforced by the
/// type rather than asked for.
pub struct GraphContent<'a> {
    library: &'a SceneLibrary,
    document: &'a Document,
    /// The scenes whose origin holds a newer version, for the Update button.
    outdated: &'a BTreeMap<SceneId, NewVersion>,
    commands: &'a mut CommandQueue,
    /// What is wrong on each node that has an error, for its badge.
    node_errors: BTreeMap<NodeId, String>,
    /// The node an error toast points at while the pointer is on it.
    highlighted: Option<NodeId>,
}

impl<'a> GraphContent<'a> {
    pub fn new(
        library: &'a SceneLibrary,
        document: &'a Document,
        outdated: &'a BTreeMap<SceneId, NewVersion>,
        commands: &'a mut CommandQueue,
        node_errors: BTreeMap<NodeId, String>,
        highlighted: Option<NodeId>,
    ) -> Self {
        Self {
            library,
            document,
            outdated,
            commands,
            node_errors,
            highlighted,
        }
    }
}

impl NodeContent for GraphContent<'_> {
    type Node = GraphNode;
    type Id = NodeId;

    fn inputs(&mut self, node: &GraphNode) -> Vec<InputSpec> {
        node.input_pins()
            .iter()
            .map(|pin| InputSpec {
                id: input_id(pin.name()),
                label: pin.label().to_owned(),
                color: pin_color_for(pin.data_type()),
                policy: ConnectionPolicy::Single,
            })
            .collect()
    }

    fn outputs(&mut self, node: &GraphNode) -> Vec<OutputSpec> {
        node.output_pin_specs()
            .iter()
            .map(|spec| OutputSpec {
                id: output_id(&spec.name),
                label: spec.name.clone(),
                color: pin_color_for(spec.data_type),
            })
            .collect()
    }

    fn title(&mut self, node: &GraphNode) -> String {
        node.name(self.document.resolved_scenes())
    }

    /// The title, a badge when something is wrong on the node, a button when
    /// the library has another version of what it runs, and an outline while
    /// an error toast points at it.
    fn header(&mut self, ui: &mut Ui, id: NodeId, node: &GraphNode) {
        let title = self.title(node);
        let outdated: Vec<SceneId> = node
            .scenes()
            .into_iter()
            .filter(|scene| self.outdated.contains_key(scene))
            .collect();
        ui.horizontal(|ui| {
            let title = ui.add(
                egui::Label::new(title)
                    .selectable(false)
                    .sense(egui::Sense::click()),
            );
            let scenes = node.scenes();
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
        if self.highlighted == Some(id) {
            ui.painter().rect_stroke(
                ui.max_rect().expand(6.0),
                4.0,
                Stroke::new(3.0, ui.visuals().warn_fg_color),
                StrokeKind::Outside,
            );
        }
    }

    fn body(&mut self, ui: &mut Ui, id: NodeId, node: &GraphNode) {
        match node.authored() {
            AuthoredNode::Scene(_) => {}
            AuthoredNode::Switcher(switcher) => draw_switcher_body(
                ui,
                switcher,
                node.active_card(),
                id,
                self.library,
                self.document,
                self.commands,
            ),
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
fn pin_color_for(data_type: DataType) -> Color32 {
    match data_type {
        DataType::Image => IMAGE_PIN_COLOR,
        DataType::Float => FLOAT_PIN_COLOR,
        DataType::Bool => BOOL_PIN_COLOR,
        DataType::Int => INT_PIN_COLOR,
        DataType::Vec2 => VEC2_PIN_COLOR,
        DataType::Color => COLOR_PIN_COLOR,
        _ => OTHER_PIN_COLOR,
    }
}
