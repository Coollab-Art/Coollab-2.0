//! How Coollab's UiNodes look on the canvas: which pins they have, their
//! title, which wires may be drawn, and what a wire's badge says. What a
//! UiNode is set to - its values, the scenes picked for its function inputs -
//! is edited in the Inspector, not in its body.
//!
//! A UiNode's pins are read off what the projection derives of it (`DerivedPins`, found by the
//! UiNode's id) - the interface taken from the same `Scene` the compiler places. There is
//! no second description of a UiNode's shape here to drift out of step with
//! it. See `181-Pins Belong to the Node.md`.

use crate::attribute_icons::{DISABLED_ICON, ENABLED_ICON, attribute_icon};
use crate::command::{CommandQueue, commands};
use crate::document::{
    DerivedEntries, DerivedPins, Document, NodeId, Origin, PinKind, ProjectedNode, SceneId, UiNode,
    UiNodeKind, WirePlug, input_id, output_id,
};
use crate::preview_profile::PreviewProfile;
use crate::theme::Theme;
use crate::theme::with_alpha;
use crate::type_look::{header_color, pin_look};
use crate::widgets::{icon_toggle, read_only_icon_toggle};
use egui::{Color32, RichText, Stroke, StrokeKind, Ui};
use egui_noodle::{
    ConnectionPolicy, InPin, InputId, InputSpec, NodeContent, NodeShape, OutPin, OutputId,
    OutputSpec, PinLook, Tip, Wire,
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
    outdated: &'a BTreeMap<SceneId, Origin>,
    commands: &'a mut CommandQueue,
    /// What is wrong on each UiNode that has an error, for its badge.
    node_errors: BTreeMap<NodeId, String>,
    /// The UiNodes an error points at while the pointer is on it.
    highlighted: Vec<NodeId>,
    /// What each UiNode's badge reads, while the performance setting is on.
    performance_badges: Option<PerformanceBadges<'a>>,
    /// The theme the type colours are picked for.
    theme: Theme,
    /// The UiNode whose Update button was clicked this frame: its menu of updates opens.
    update_menu_requested: Option<NodeId>,
    /// A UiNode drawn that the document does not hold, with what is derived of it: an entry of
    /// the nodes menu, a UiNode measured before it is added.
    imagined: Option<(NodeId, &'a DerivedPins)>,
}

/// What the UiNodes' performance badges read.
#[derive(Clone, Copy)]
pub struct PerformanceBadges<'a> {
    pub profile: &'a PreviewProfile,
    /// The time a frame has on the display: what the badge is a share of.
    pub frame_budget: Duration,
}

impl<'a> GraphContent<'a> {
    #[expect(
        clippy::too_many_arguments,
        reason = "independent handles the canvas reads, no one of them a setting of another"
    )]
    pub fn new(
        document: &'a Document,
        outdated: &'a BTreeMap<SceneId, Origin>,
        commands: &'a mut CommandQueue,
        node_errors: BTreeMap<NodeId, String>,
        highlighted: Vec<NodeId>,
        performance_badges: Option<PerformanceBadges<'a>>,
        theme: Theme,
        imagined: Option<(NodeId, &'a DerivedPins)>,
    ) -> Self {
        Self {
            document,
            outdated,
            commands,
            node_errors,
            highlighted,
            performance_badges,
            theme,
            update_menu_requested: None,
            imagined,
        }
    }

    /// `node`, the UiNode `id`, with what is derived of it; `None` while nothing is.
    fn projected<'n>(&self, id: NodeId, node: &'n UiNode) -> Option<ProjectedNode<'n>>
    where
        'a: 'n,
    {
        let derived = match self.imagined {
            Some((imagined, derived)) if imagined == id => derived,
            Some(_) | None => self.document.derived(id)?,
        };
        Some(ProjectedNode { node, derived })
    }

    /// The UiNode whose Update button was clicked while it was shown, whose menu of updates
    /// opens.
    pub fn update_menu_requested(&self) -> Option<NodeId> {
        self.update_menu_requested
    }
}

impl NodeContent for GraphContent<'_> {
    type Node = UiNode;
    type Id = NodeId;

    /// A UiNode another owns - the function placed into one of its inputs - is shown inside it,
    /// in the Inspector.
    fn is_shown(&mut self, _: NodeId, node: &UiNode) -> bool {
        node.owner().is_none()
    }

    /// A split input's own pin is its rest, which its members' pins
    /// override. An inherited input's is dimmed: it takes what the graph
    /// holding the UiNode inherits, unless a wire overrides it. An input
    /// taking the argument of the function every wire out of the UiNode
    /// passes it as says so.
    fn inputs(&mut self, id: NodeId, node: &UiNode) -> Vec<InputSpec> {
        let Some(node) = self.projected(id, node) else {
            return Vec::new();
        };
        node.input_pins()
            .into_iter()
            .map(|pin| {
                let look = pin_look(&pin.slot_type, pin.archetype_part, self.theme);
                let is_function_argument =
                    pin.path.member.is_root() && node.is_function_argument(&pin.path.slot);
                InputSpec {
                    id: pin.id,
                    label: match (pin.kind, pin.canvas_label) {
                        (PinKind::Split, None) => "(rest)".to_owned(),
                        (PinKind::Split, Some(label)) => format!("{label} (rest)"),
                        (PinKind::Plain | PinKind::Inherited, label) => label.unwrap_or_default(),
                    },
                    note: is_function_argument.then(|| ARGUMENT_NOTE.to_owned()),
                    look: match pin.kind {
                        PinKind::Inherited => PinLook {
                            color: look.color.gamma_multiply(INHERITED_PIN_OPACITY),
                            ..look
                        },
                        PinKind::Plain | PinKind::Split => look,
                    },
                    policy: ConnectionPolicy::Single,
                }
            })
            .collect()
    }

    fn outputs(&mut self, id: NodeId, node: &UiNode) -> Vec<OutputSpec> {
        let Some(node) = self.projected(id, node) else {
            return Vec::new();
        };
        node.output_pins()
            .into_iter()
            .map(|pin| OutputSpec {
                id: pin.id,
                look: pin_look(&pin.slot_type, pin.archetype_part, self.theme),
                label: pin.canvas_label.unwrap_or_default(),
            })
            .collect()
    }

    fn title(&mut self, id: NodeId, node: &UiNode) -> String {
        let entries = self.document.entries();
        match self.projected(id, node) {
            Some(node) => node.name(entries),
            None => node.name_with(None, entries),
        }
    }

    /// The title, a badge when something is wrong on the UiNode, a button when
    /// what it runs has another version, and an outline while
    /// an error toast points at it.
    fn header(&mut self, ui: &mut Ui, id: NodeId, node: &UiNode) {
        let title = self.title(id, node);
        let Some(node) = self.projected(id, node) else {
            return;
        };
        // What it runs besides what it places too - the default functions its unwired inputs
        // place, the modules its code imports: the one place their copies show.
        let is_outdated = self.document.runs_outdated(id, self.outdated);
        // egui-noodle sets the header's text to what reads on its fill.
        let title_ink = (ui.visuals().override_text_color).unwrap_or(ui.visuals().text_color());
        ui.horizontal(|ui| {
            // Senses nothing, so a click on it reaches the UiNode's frame:
            // selecting it, or opening its menu (`NodeGraphState::node_menu`).
            ui.add(egui::Label::new(title).selectable(false));
            node_toggles(
                ui,
                id,
                node,
                self.document.entries(),
                title_ink,
                self.commands,
            );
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
            if node.interface_state().is_pending() {
                ui.add(
                    egui::Label::new(
                        RichText::new("loading")
                            .italics()
                            .color(with_alpha(title_ink, 0.7)),
                    )
                    .selectable(false),
                )
                .on_hover_text("Its pins show once its code is read");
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
            if is_outdated
                && ui
                    .small_button("Update")
                    .on_hover_text("What this node runs has a newer version: choose how to use it")
                    .clicked()
            {
                self.update_menu_requested = Some(id);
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

    /// Allowed, or refused with UiNodes to insert on it, which the drop offers:
    /// as `graph.connect` answers.
    fn may_connect(&mut self, from: OutPin<NodeId>, to: InPin<NodeId>) -> bool {
        self.document.compute_plug(from, to).may_connect()
    }

    fn header_color(&mut self, id: NodeId, node: &UiNode) -> Option<Color32> {
        Some(header_color(self.projected(id, node)?, self.theme))
    }

    /// What crosses the scene's boundary points the way it crosses it: an
    /// input's pin at its right tip, an output's at its left; a Value, which
    /// crosses nothing, a plain pill. One drawing several pins on a side - a
    /// split Bundle - keeps its box, where each has a row.
    fn shape(&mut self, id: NodeId, node: &UiNode) -> NodeShape {
        if let Some(projected) = self.projected(id, node)
            && (projected.input_pins().len() > 1 || projected.output_pins().len() > 1)
        {
            return NodeShape::HeaderBox;
        }
        match node.kind() {
            UiNodeKind::Input(_) | UiNodeKind::InheritedInput(_) => {
                NodeShape::PointedPill { tip: Tip::Right }
            }
            UiNodeKind::Output(_) => NodeShape::PointedPill { tip: Tip::Left },
            UiNodeKind::Value(_) => NodeShape::Pill,
            UiNodeKind::Placement { .. } | UiNodeKind::TableOfParticles(_) => NodeShape::HeaderBox,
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
    fn may_be_removed(&mut self, _: NodeId, node: &UiNode) -> bool {
        !node.kind().is_locked()
    }

    /// The conversion the wire applies, where it has a choice.
    fn wire_badge(&mut self, wire: &Wire<NodeId>) -> Option<&str> {
        self.document.projected_plug(*wire)?.badge.as_deref()
    }

    /// A UiNode sits on a wire by its first main input and its first main
    /// output. One with neither cannot.
    fn chain_pins(&mut self, id: NodeId, node: &UiNode) -> Option<(InputId, OutputId)> {
        let interface = self.projected(id, node)?.interface()?;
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
        let interface = self.projected(id, node)?.interface()?;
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

/// What a role input says, after its label, when a wire passes its Brick as a function: its
/// value is that function's argument.
const ARGUMENT_NOTE: &str = "<- argument";

/// A UiNode's icon toggles: an eye for whether it takes part, where it can
/// be left out, and a rule's or a pack's attributes, each turning on or off
/// what it drives. A particle scene running as a whole system in a particle
/// scene shows the attributes its system drives, read-only: they are set
/// inside it. In
/// `ink`, the title's.
pub fn node_toggles(
    ui: &mut Ui,
    id: NodeId,
    node: ProjectedNode<'_>,
    entries: &DerivedEntries,
    ink: Color32,
    commands: &mut CommandQueue,
) {
    if node.may_be_disabled() {
        let enabled = node.enabled();
        let (icon, hover) = if enabled {
            (
                ENABLED_ICON,
                "Takes part in its particle system: click to leave it out",
            )
        } else {
            (
                DISABLED_ICON,
                "Left out of its particle system, kept with its wiring: click to bring it back",
            )
        };
        if icon_toggle(ui, icon, enabled, ink, "Enabled", hover).clicked() {
            commands.push(commands::graph::SetEnabled {
                node: id,
                enabled: !enabled,
            });
        }
    }
    for role in node.roles_driven_inside(entries) {
        read_only_icon_toggle(
            ui,
            attribute_icon(*role),
            ink,
            &format!("Drive {}", role.label()),
            &format!("Its particles' {} is driven inside the scene", role.label()),
        );
    }
    for (role, slot, on) in node.input_values().drive_toggles() {
        let name = format!("Drive {}", role.label());
        let hover = if on {
            format!("Drives its {}: click to stop", role.label())
        } else {
            format!("Leaves its {} be: click to drive it", role.label())
        };
        if icon_toggle(ui, attribute_icon(role), on, ink, &name, &hover).clicked() {
            commands.push(commands::graph::SetSlotValue {
                node: id,
                slot,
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
