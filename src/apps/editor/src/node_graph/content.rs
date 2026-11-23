//! How Coollab's UiNodes look on the canvas: which pins they have, their
//! title, which wires may be drawn, and what a wire's badge says. What a
//! UiNode is set to - its values, the scenes picked for its function slots -
//! is edited in the Inspector, not in its body.
//!
//! A UiNode's pins are read off the UiNode itself - the interface the payload
//! carries, taken from the same `CallableScene` the compiler places. There is
//! no second description of a UiNode's shape here to drift out of step with
//! it. See `181-Pins Belong to the Node.md`.

use crate::attribute_icons::{DISABLED_ICON, ENABLED_ICON, attribute_icon};
use crate::command::{CommandQueue, commands};
use crate::document::{
    Document, EntryInProject, NewVersion, NodeId, PinKind, SceneId, UiNode, UiNodeKind, WirePlug,
    input_id, output_id,
};
use crate::preview_profile::PreviewProfile;
use crate::theme::Theme;
use crate::theme::with_alpha;
use crate::type_colors::{family_of, family_of_node, pin_dots};
use crate::widgets::icon_toggle;
use egui::{Color32, RichText, Stroke, StrokeKind, Ui};
use egui_noodle::{
    ConnectionPolicy, InPin, InputId, InputSpec, NodeContent, NodeShape, OutPin, OutputId,
    OutputSpec, Tip, Wire, WireLine,
};
use slots::prelude::{BoolValue, Value};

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
    /// What is wrong on each UiNode that has an error, for its badge.
    node_errors: BTreeMap<NodeId, String>,
    /// The UiNodes an error points at while the pointer is on it.
    highlighted: Vec<NodeId>,
    /// What each UiNode's badge reads, while the performance setting is on.
    performance_badges: Option<PerformanceBadges<'a>>,
    /// The theme the type colours are picked for.
    theme: Theme,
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
        outdated: &'a BTreeMap<SceneId, NewVersion>,
        commands: &'a mut CommandQueue,
        node_errors: BTreeMap<NodeId, String>,
        highlighted: Vec<NodeId>,
        performance_badges: Option<PerformanceBadges<'a>>,
        theme: Theme,
    ) -> Self {
        Self {
            document,
            outdated,
            commands,
            node_errors,
            highlighted,
            performance_badges,
            theme,
        }
    }

    /// The menu of the UiNode `id`, a right-click on its title away:
    /// previewing it, enabling or disabling a rule or a Table of particles,
    /// converting a Value into an Input or back, and following what each
    /// scene it runs came from (`scenes`).
    fn node_menu(&mut self, ui: &mut Ui, id: NodeId, node: &UiNode, scenes: &[SceneId]) {
        if !node.output_pins().is_empty() && ui.button("Preview this node").clicked() {
            self.commands
                .push(commands::preview::ShowNode { node: Some(id) });
            ui.close();
        }
        let mut enabled = node.enabled();
        if node.may_be_disabled() && ui.checkbox(&mut enabled, "Enabled").changed() {
            self.commands
                .push(commands::graph::SetEnabled { node: id, enabled });
            ui.close();
        }
        match node.kind() {
            UiNodeKind::Value(_) => {
                if ui.button("Convert to input").clicked() {
                    self.commands
                        .push(commands::graph::ConvertToInput { node: Some(id) });
                    ui.close();
                }
            }
            UiNodeKind::Input(input) if input.takes_a_value() => {
                if ui.button("Convert to local value").clicked() {
                    self.commands
                        .push(commands::graph::ConvertToLocalValue { node: Some(id) });
                    ui.close();
                }
            }
            UiNodeKind::Input(_)
            | UiNodeKind::Scene(_)
            | UiNodeKind::InheritedInput(_)
            | UiNodeKind::Output(_)
            | UiNodeKind::Rule(_)
            | UiNodeKind::TableOfParticles(_) => {}
        }
        // One per scene it runs: the one it places, then those picked for
        // its function slots, each named once there are several.
        let named = scenes.len() > 1;
        for &scene in scenes {
            let in_project = self.document.scene(scene);
            let mut follows = in_project.is_some_and(EntryInProject::follows_origin);
            let label = match (named, in_project) {
                (true, Some(in_project)) => format!("Follow what {} came from", in_project.name()),
                (true, None) | (false, _) => "Follow what it came from".to_owned(),
            };
            if ui
                .checkbox(&mut follows, label)
                .on_hover_text("Take each newer version of its file or library entry at once")
                .changed()
            {
                self.commands
                    .push(commands::scene::SetFollowsOrigin { scene, follows });
                ui.close();
            }
        }
    }
}

impl NodeContent for GraphContent<'_> {
    type Node = UiNode;
    type Id = NodeId;

    /// A split input's own pin is its rest, which its members' pins
    /// override. An inherited input's is dimmed: it takes what the graph
    /// holding the UiNode inherits, unless a wire overrides it.
    fn inputs(&mut self, node: &UiNode) -> Vec<InputSpec> {
        node.input_pins()
            .into_iter()
            .map(|pin| {
                let color = family_of(&pin.slot_type).color(self.theme);
                InputSpec {
                    id: pin.id,
                    label: match pin.kind {
                        PinKind::Split => format!("{} (rest)", pin.label),
                        PinKind::Plain | PinKind::Inherited => pin.label.clone(),
                    },
                    color: match pin.kind {
                        PinKind::Inherited => color.gamma_multiply(INHERITED_PIN_OPACITY),
                        PinKind::Plain | PinKind::Split => color,
                    },
                    dots: pin_dots(&pin.slot_type),
                    policy: ConnectionPolicy::Single,
                }
            })
            .collect()
    }

    fn outputs(&mut self, node: &UiNode) -> Vec<OutputSpec> {
        node.output_pins()
            .into_iter()
            .map(|pin| OutputSpec {
                id: pin.id,
                color: family_of(&pin.slot_type).color(self.theme),
                dots: pin_dots(&pin.slot_type),
                label: pin.label,
            })
            .collect()
    }

    fn title(&mut self, node: &UiNode) -> String {
        node.name(self.document.entries())
    }

    /// The title, a badge when something is wrong on the UiNode, a button when
    /// the library has another version of what it runs, and an outline while
    /// an error toast points at it.
    fn header(&mut self, ui: &mut Ui, id: NodeId, node: &UiNode) {
        let title = self.title(node);
        let scenes = node.entries();
        let outdated: Vec<SceneId> = scenes
            .iter()
            .copied()
            .filter(|scene| self.outdated.contains_key(scene))
            .collect();
        // egui-noodle sets the header's text to what reads on its fill.
        let title_ink = (ui.visuals().override_text_color).unwrap_or(ui.visuals().text_color());
        ui.horizontal(|ui| {
            let title = ui.add(
                egui::Label::new(title)
                    .selectable(false)
                    .sense(egui::Sense::click()),
            );
            title.context_menu(|ui| self.node_menu(ui, id, node, &scenes));
            node_toggles(ui, id, node, title_ink, self.commands);
            if self.document.is_unused_input(id) {
                ui.add(
                    egui::Label::new(
                        RichText::new("unused")
                            .italics()
                            .color(with_alpha(title_ink, 0.7)),
                    )
                    .selectable(false),
                )
                .on_hover_text("Nothing reads this input: wire it into a node, or delete it");
            }
            if let Some(what) = self.node_errors.get(&id) {
                ui.add(
                    egui::Label::new(
                        RichText::new("⚠")
                            .color(title_ink)
                            .background_color(ui.visuals().error_fg_color),
                    )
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
        if self.highlighted.contains(&id) {
            ui.painter().rect_stroke(
                ui.max_rect().expand(6.0),
                4.0,
                Stroke::new(3.0, ui.visuals().warn_fg_color),
                StrokeKind::Outside,
            );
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

    /// Allowed, or refused with UiNodes to bridge it, which the drop offers:
    /// as `graph.connect` answers.
    fn may_connect(&mut self, from: OutPin<NodeId>, to: InPin<NodeId>) -> bool {
        self.document.compute_plug(from, to).may_connect()
    }

    /// Its family's colour (`type_colors::family_of_node`).
    fn header_color(&mut self, node: &UiNode) -> Option<Color32> {
        Some(family_of_node(node).color(self.theme))
    }

    /// What crosses the scene's boundary points the way it crosses it: an
    /// input's pin at its right tip, an output's at its left; a Value, which
    /// crosses nothing, a plain pill. One drawing several pins on a side - a
    /// split Bundle - keeps its box, where each has a row.
    fn shape(&mut self, node: &UiNode) -> NodeShape {
        if node.input_pins().len() > 1 || node.output_pins().len() > 1 {
            return NodeShape::HeaderBox;
        }
        match node.kind() {
            UiNodeKind::Input(_) | UiNodeKind::InheritedInput(_) => {
                NodeShape::PointedPill { tip: Tip::Right }
            }
            UiNodeKind::Output(_) => NodeShape::PointedPill { tip: Tip::Left },
            UiNodeKind::Value(_) => NodeShape::Pill,
            UiNodeKind::Scene(_) | UiNodeKind::Rule(_) | UiNodeKind::TableOfParticles(_) => {
                NodeShape::HeaderBox
            }
        }
    }

    /// Its performance badge, while the setting is on: above it, so it never
    /// makes the UiNode grow.
    fn above(&mut self, ui: &mut Ui, id: NodeId, _node: &UiNode) {
        if let Some(badges) = &self.performance_badges
            && let Some(timing) = badges.profile.node_timing(id)
        {
            show_performance_badge(ui, timing, badges.frame_budget);
        }
    }

    /// Every UiNode but one playing its scene's part (`UiNodeKind::is_locked`).
    fn may_be_removed(&mut self, node: &UiNode) -> bool {
        !node.kind().is_locked()
    }

    /// The conversion the wire applies, where it has a choice.
    fn wire_badge(&mut self, wire: &Wire<NodeId>) -> Option<&str> {
        self.document.projected_plug(*wire)?.badge.as_deref()
    }

    /// A UiNode sits on a wire by its first main input and its first main
    /// output. One with neither cannot.
    fn chain_pins(&mut self, node: &UiNode) -> Option<(InputId, OutputId)> {
        let interface = node.interface()?;
        let input = interface.main_inputs().into_iter().next()?;
        let output = interface.main_outputs().into_iter().next()?;
        Some((
            input_id(input.contract.id.as_str()),
            output_id(output.contract.id.as_str()),
        ))
    }

    /// Its first main input taking the wire's source and its first main
    /// output feeding the wire's target, the two halves of
    /// [`Document::verify_move_into_wire`].
    fn pins_onto_wire(
        &mut self,
        id: NodeId,
        node: &UiNode,
        wire: &Wire<NodeId>,
    ) -> Option<(InputId, OutputId)> {
        let interface = node.interface()?;
        let plugs = |plug: WirePlug| plug.verify_plugs_or_unknown().is_ok();
        let input = (interface.main_inputs().into_iter())
            .map(|input| input_id(input.contract.id.as_str()))
            .find(|input| {
                plugs(self.document.compute_plug(
                    wire.from,
                    InPin {
                        node: id,
                        input: *input,
                    },
                ))
            })?;
        let output = (interface.main_outputs().into_iter())
            .map(|output| output_id(output.contract.id.as_str()))
            .find(|output| {
                plugs(self.document.compute_plug(
                    OutPin {
                        node: id,
                        output: *output,
                    },
                    wire.to,
                ))
            })?;
        Some((input, output))
    }
}

/// How much of its colour an inherited input's pin keeps.
const INHERITED_PIN_OPACITY: f32 = 0.35;

/// A UiNode's icon toggles: an eye for whether it takes part, where it can
/// be left out, and a rule's attributes, each turning on or off what it
/// drives. In `ink`, the title's.
pub fn node_toggles(
    ui: &mut Ui,
    id: NodeId,
    node: &UiNode,
    ink: Color32,
    commands: &mut CommandQueue,
) {
    if node.may_be_disabled() {
        let enabled = node.enabled();
        let (icon, hover) = match enabled {
            true => (
                ENABLED_ICON,
                "Takes part in its particle system: click to leave it out",
            ),
            false => (
                DISABLED_ICON,
                "Left out of its particle system, kept with its wiring: click to bring it back",
            ),
        };
        if icon_toggle(ui, icon, enabled, ink, "Enabled", hover).clicked() {
            commands.push(commands::graph::SetEnabled {
                node: id,
                enabled: !enabled,
            });
        }
    }
    // TODO(Particles) a placed partial system shows the union of its rules'
    // attributes, read-only, once a particle scene can hold another.
    for (role, pin, on) in node.drive_toggles() {
        let name = format!("Drive {}", role.label());
        let hover = match on {
            true => format!("Drives its {}: click to stop", role.label()),
            false => format!("Leaves its {} be: click to drive it", role.label()),
        };
        if icon_toggle(ui, attribute_icon(role), on, ink, &name, &hover).clicked() {
            commands.push(commands::graph::SetPinValue {
                node: id,
                pin,
                value: Some(Value::Bool(BoolValue(!on))),
            });
        }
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
