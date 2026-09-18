use super::switcher::draw_switcher_body;
use super::{DanglingWire, GraphNode, NodesMenuRequest, connectable_inputs};
use compiler::isf::Metadata;
use compiler_frontend::nodeslib::NodesLibrary;
use egui::{Color32, Pos2, Ui, Vec2};
use egui_snarl::{
    InPin, NodeId, OutPin, Snarl,
    ui::{AnyPins, NodeLayout, NodeLayoutKind, PinInfo, SnarlViewer},
};

pub(super) struct GraphViewer<'a> {
    pub(super) library: &'a NodesLibrary,
    /// How far the hosting panel moved since the last frame. See `NodeGraphState::show`.
    pub(super) viewport_shift: Vec2,
    /// Set when the user asked for the nodes menu, either way of asking.
    pub(super) menu_request: &'a mut Option<NodesMenuRequest>,
    /// Set when an edit invalidates the compiled graph.
    pub(super) edited: &'a mut bool,
}

impl<'a> SnarlViewer<GraphNode> for GraphViewer<'a> {
    fn current_transform(
        &mut self,
        to_global: &mut egui::emath::TSTransform,
        _snarl: &mut Snarl<GraphNode>,
    ) {
        to_global.translation += self.viewport_shift;
    }

    fn has_graph_menu(&mut self, _pos: Pos2, _snarl: &mut Snarl<GraphNode>) -> bool {
        true
    }

    /// Snarl only offers this on empty canvas, which is the filtering we want -
    /// so we take the position it hands us and close immediately. The menu is
    /// drawn by the app, centred on screen, rather than in this context menu:
    /// a popup here would live in snarl's transformed sublayer. Nothing is
    /// painted before closing, so there is no visible flash.
    /// See `173-Editor Graph Preview.md` and `172-Editor UI Libraries.md`.
    fn show_graph_menu(&mut self, pos: Pos2, ui: &mut Ui, _snarl: &mut Snarl<GraphNode>) {
        *self.menu_request = Some(NodesMenuRequest {
            position: pos,
            dangling_wire: None,
        });
        ui.close();
    }

    fn has_dropped_wire_menu(&mut self, _pins: AnyPins, _snarl: &mut Snarl<GraphNode>) -> bool {
        true
    }

    /// Dropping a wire in empty space asks the same menu for the node that
    /// completes it. Closed on the spot and answered by the app's modal, for the
    /// reasons `show_graph_menu` gives.
    fn show_dropped_wire_menu(
        &mut self,
        pos: Pos2,
        ui: &mut Ui,
        pins: AnyPins,
        _snarl: &mut Snarl<GraphNode>,
    ) {
        let dangling_wire = match pins {
            AnyPins::Out(outputs) => DanglingWire::FromOutputs(outputs.to_vec()),
            AnyPins::In(inputs) => DanglingWire::ToInputs(inputs.to_vec()),
        };
        *self.menu_request = Some(NodesMenuRequest {
            position: pos,
            dangling_wire: Some(dangling_wire),
        });
        ui.close();
    }

    fn connect(&mut self, from: &OutPin, to: &InPin, snarl: &mut Snarl<GraphNode>) {
        snarl.connect(from.id, to.id);
        *self.edited = true;
    }

    fn disconnect(&mut self, from: &OutPin, to: &InPin, snarl: &mut Snarl<GraphNode>) {
        snarl.disconnect(from.id, to.id);
        *self.edited = true;
    }

    fn drop_inputs(&mut self, pin: &InPin, snarl: &mut Snarl<GraphNode>) {
        *self.edited |= snarl.drop_inputs(pin.id) > 0;
    }

    fn drop_outputs(&mut self, pin: &OutPin, snarl: &mut Snarl<GraphNode>) {
        *self.edited |= snarl.drop_outputs(pin.id) > 0;
    }

    fn title(&mut self, node: &GraphNode) -> String {
        match node {
            GraphNode::Classical(classical) => {
                if self.library.find(&classical.definition).is_some() {
                    classical.definition.name.clone()
                } else {
                    format!("{} (missing)", classical.definition.name)
                }
            }
            GraphNode::Switcher(_) => "Switcher".to_owned(),
        }
    }

    fn node_layout(
        &mut self,
        default: NodeLayout,
        node: NodeId,
        _inputs: &[InPin],
        _outputs: &[OutPin],
        snarl: &Snarl<GraphNode>,
    ) -> NodeLayout {
        // Classical nodes have a tall list of inputs and one output - Coil
        // (horizontal: in | body | out) reads best. The switcher has a wide
        // thumbnail row body, so Sandwich (stacked vertically) avoids the
        // body colliding with the output-pin column.
        match &snarl[node] {
            GraphNode::Classical(_) => default,
            GraphNode::Switcher(_) => NodeLayout {
                kind: NodeLayoutKind::Sandwich,
                ..default
            },
        }
    }

    fn show_header(
        &mut self,
        node: NodeId,
        _inputs: &[InPin],
        _outputs: &[OutPin],
        ui: &mut Ui,
        snarl: &mut Snarl<GraphNode>,
    ) {
        // Default `show_header` calls `ui.label(...)`, which in recent egui is
        // selectable and swallows the drag. Use a non-selectable label so the
        // header remains grabbable for dragging the node.
        let title = self.title(&snarl[node]);
        ui.add(egui::Label::new(title).selectable(false));
    }

    fn inputs(&mut self, node: &GraphNode) -> usize {
        match node {
            GraphNode::Classical(classical) => {
                connectable_inputs(self.library, &classical.definition).len()
            }
            GraphNode::Switcher(_) => 0,
        }
    }

    fn outputs(&mut self, node: &GraphNode) -> usize {
        match node {
            // Every ISF node produces exactly one output image.
            GraphNode::Classical(_) => 1,
            GraphNode::Switcher(_) => 1,
        }
    }

    fn show_input(
        &mut self,
        pin: &InPin,
        ui: &mut Ui,
        snarl: &mut Snarl<GraphNode>,
    ) -> impl egui_snarl::ui::SnarlPin + 'static {
        let GraphNode::Classical(classical) = &snarl[pin.id.node] else {
            return PinInfo::circle();
        };
        let inputs = connectable_inputs(self.library, &classical.definition);
        let Some(blueprint) = inputs.get(pin.id.input) else {
            return PinInfo::circle();
        };
        let label = blueprint.LABEL.as_deref().unwrap_or(&blueprint.NAME);
        ui.add(egui::Label::new(label).selectable(false));
        PinInfo::circle().with_fill(pin_color_for(&blueprint.metadata))
    }

    fn show_output(
        &mut self,
        pin: &OutPin,
        ui: &mut Ui,
        snarl: &mut Snarl<GraphNode>,
    ) -> impl egui_snarl::ui::SnarlPin + 'static {
        let node = &snarl[pin.id.node];
        match node {
            GraphNode::Classical(_) | GraphNode::Switcher(_) => {
                // Both node kinds currently emit an image.
                ui.add(egui::Label::new("image").selectable(false));
                PinInfo::circle().with_fill(IMAGE_PIN_COLOR)
            }
        }
    }

    fn has_body(&mut self, node: &GraphNode) -> bool {
        match node {
            GraphNode::Classical(_) => false,
            GraphNode::Switcher(_) => true,
        }
    }

    fn show_body(
        &mut self,
        node: NodeId,
        _inputs: &[InPin],
        _outputs: &[OutPin],
        ui: &mut Ui,
        snarl: &mut Snarl<GraphNode>,
    ) {
        let library = self.library;
        let GraphNode::Switcher(switcher) = &mut snarl[node] else {
            return;
        };
        draw_switcher_body(ui, switcher, node, library);
    }
}

const IMAGE_PIN_COLOR: Color32 = Color32::from_rgb(0xb0, 0x00, 0xb0);
const FLOAT_PIN_COLOR: Color32 = Color32::from_rgb(0xb0, 0x00, 0x00);
const BOOL_PIN_COLOR: Color32 = Color32::from_rgb(0x00, 0xb0, 0x00);
const LONG_PIN_COLOR: Color32 = Color32::from_rgb(0xb0, 0x70, 0x00);
const POINT2D_PIN_COLOR: Color32 = Color32::from_rgb(0x00, 0x70, 0xb0);
const COLOR_PIN_COLOR: Color32 = Color32::from_rgb(0xff, 0xa5, 0x00);
const EVENT_PIN_COLOR: Color32 = Color32::from_rgb(0xb0, 0xb0, 0xb0);
const AUDIO_PIN_COLOR: Color32 = Color32::from_rgb(0x6c, 0x5c, 0xe7);

fn pin_color_for(metadata: &Metadata) -> Color32 {
    match metadata {
        Metadata::Image {} => IMAGE_PIN_COLOR,
        Metadata::Float { .. } => FLOAT_PIN_COLOR,
        Metadata::Bool { .. } => BOOL_PIN_COLOR,
        Metadata::Long { .. } => LONG_PIN_COLOR,
        Metadata::Point2D { .. } => POINT2D_PIN_COLOR,
        Metadata::Color { .. } => COLOR_PIN_COLOR,
        Metadata::Event {} => EVENT_PIN_COLOR,
        Metadata::Audio { .. } | Metadata::AudioFFT { .. } => AUDIO_PIN_COLOR,
    }
}
