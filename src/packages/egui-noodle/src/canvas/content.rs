use super::{NodeShape, PinShape};
use crate::{ConnectionPolicy, InPin, InputId, NodeIdentifier, OutPin, OutputId, Wire};
use egui::{Color32, Ui};

/// How the application draws its nodes. Content only: it sees each node's
/// payload **read-only** and never the graph, so nothing it does can change
/// the model or invalidate the layout mid-frame. Anything a body wants to
/// change - a value edited in a widget, a card clicked - it reports to the
/// application through whatever channel the implementing type carries (a
/// command queue, say), and the application applies it afterwards, exactly
/// as it applies the canvas's own events. Why read-only:
/// `200-Application Owns Identity.md`.
///
/// The `Ui` handed to each method is inside the node's frame, with its style
/// pre-scaled so text stays crisp when zoomed in: sizes read from the `Ui`
/// (`ui.spacing()`, text styles) are right as they are, and a hard-coded size
/// must be multiplied by [`content_scale`](super::content_scale).
pub trait NodeContent {
    /// What the application stores per node - `Graph<Self::Node, Self::Id>`.
    type Node;
    /// How the application identifies a node.
    type Id: NodeIdentifier;

    fn inputs(&mut self, node: &Self::Node) -> Vec<InputSpec>;
    fn outputs(&mut self, node: &Self::Node) -> Vec<OutputSpec>;

    fn title(&mut self, node: &Self::Node) -> String;

    /// Whether `node` is drawn: a node hidden is neither drawn nor pointed at, nor is a wire
    /// touching it. Defaults to shown.
    fn is_shown(&mut self, node: &Self::Node) -> bool {
        let _ = node;
        true
    }

    /// The header's fill, per node - a category colour, say. `None` takes the
    /// style's `header_fill`.
    fn header_color(&mut self, node: &Self::Node) -> Option<Color32> {
        let _ = node;
        None
    }

    /// The outline `node` is drawn with. Defaults to a box with a header.
    fn shape(&mut self, node: &Self::Node) -> NodeShape {
        let _ = node;
        NodeShape::HeaderBox
    }

    /// Drawn just above `node`'s outline, centred: never part of its size,
    /// of where its pins go, or of what picks it. Defaults to nothing.
    fn above(&mut self, ui: &mut Ui, id: Self::Id, node: &Self::Node) {
        let _ = (ui, id, node);
    }

    /// The header row. Defaults to the title as a non-selectable label - a
    /// selectable one would swallow the drag that moves the node. A pill
    /// draws only it.
    fn header(&mut self, ui: &mut Ui, id: Self::Id, node: &Self::Node) {
        let _ = id;
        let title = self.title(node);
        ui.add(egui::Label::new(title).selectable(false));
    }

    /// Between the input and output pin columns. Defaults to nothing.
    fn body(&mut self, ui: &mut Ui, id: Self::Id, node: &Self::Node) {
        let _ = (ui, id, node);
    }

    /// The row next to one input pin. Defaults to the label, then its note,
    /// weaker.
    fn input_row(&mut self, ui: &mut Ui, input: &InputSpec) {
        ui.add(egui::Label::new(&input.label).selectable(false));
        if let Some(note) = &input.note {
            ui.add(egui::Label::new(egui::RichText::new(note).weak()).selectable(false));
        }
    }

    /// The row next to one output pin. Defaults to the label.
    fn output_row(&mut self, ui: &mut Ui, output: &OutputSpec) {
        ui.add(egui::Label::new(&output.label).selectable(false));
    }

    /// How `wire` is drawn - two lines for one carrying many values, say.
    /// Defaults to one line.
    fn wire_line(&mut self, wire: &Wire<Self::Id>) -> WireLine {
        let _ = wire;
        WireLine::Single
    }

    /// Whether a wire from `from` may land on `to`: what a dragged wire's
    /// drop targets are highlighted by, and what releasing it on a pin asks
    /// before reporting [`ConnectRequested`](super::CanvasEvent::ConnectRequested).
    /// Asked once per pin when a wire drag starts. Defaults to every pair;
    /// the canvas itself already refuses a node wired into itself.
    fn may_connect(&mut self, from: OutPin<Self::Id>, to: InPin<Self::Id>) -> bool {
        let _ = (from, to);
        true
    }

    /// Whether a delete or a cut stroke may remove `node`. One that may not
    /// stays out of the [`DeleteRequested`](super::CanvasEvent::DeleteRequested)
    /// event, so no chain is bridged over it. Defaults to every node.
    fn may_be_removed(&mut self, node: &Self::Node) -> bool {
        let _ = node;
        true
    }

    /// A short text drawn on `wire` near its input end - what the wire does
    /// to what it carries, say - which a click selects the wire by. Asked
    /// every frame: keep it rather than build it. Defaults to none.
    fn wire_badge(&mut self, wire: &Wire<Self::Id>) -> Option<&str> {
        let _ = wire;
        None
    }

    /// The pins a node sits on a wire by: the input the wire's source feeds,
    /// and the output feeding the wire's target. `None` for a node that
    /// cannot sit on a wire. What a delete closes a chain over
    /// ([`Graph::bridges_over`](crate::Graph::bridges_over)). Defaults to the
    /// first of each.
    fn chain_pins(&mut self, node: &Self::Node) -> Option<(InputId, OutputId)> {
        let input = self.inputs(node).first()?.id;
        let output = self.outputs(node).first()?.id;
        Some((input, output))
    }

    /// The pins the node `id`, dragged over `wire`, is inserted into it by;
    /// `None` when it can't go there: the canvas shows the wire refusing, and
    /// releasing does nothing. Asked once per wire it enters. Defaults to
    /// its [`Self::chain_pins`], whatever the wire.
    fn pins_onto_wire(
        &mut self,
        id: Self::Id,
        node: &Self::Node,
        wire: &Wire<Self::Id>,
    ) -> Option<(InputId, OutputId)> {
        let _ = (id, wire);
        self.chain_pins(node)
    }
}

/// How a wire is drawn: what it means is the application's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WireLine {
    #[default]
    Single,
    /// Two lines side by side, in its colour.
    Double,
}

/// How a pin is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PinLook {
    /// The pin's fill.
    pub color: Color32,
    /// Small dots drawn inside the pin, 0 for none and at most
    /// [`MAX_PIN_DOTS`](crate::MAX_PIN_DOTS): a count the application gives
    /// meaning to (a value's dimension, say).
    pub dots: u8,
    pub shape: PinShape,
}

pub struct InputSpec {
    pub id: InputId,
    pub label: String,
    /// A short text after the label, drawn weaker: what the pin stands for
    /// beside its name.
    pub note: Option<String>,
    pub look: PinLook,
    pub policy: ConnectionPolicy,
}

pub struct OutputSpec {
    pub id: OutputId,
    pub label: String,
    pub look: PinLook,
}
