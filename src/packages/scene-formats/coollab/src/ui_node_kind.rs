//! What a UiNode of the graph format is: the call of a scene, one of its
//! graph's own inputs or outputs, which make the graph's interface
//! (`graph_scene`), or a value local to its graph. What the document stores
//! of it, and what the lowering matches on.

use compiler::variable_id_of_unwired_pin;
use runtime::operations::prelude::DataType;
use scene_format::SceneId;
use serde::{Deserialize, Serialize};
use slots::prelude::{ColorValue, ValueMetadata};
use slots::{
    Accepts, AlphaEncoding, ClockRole, ColorSpace, Encoding, FloatWidth, InheritedRole, InputSlot,
    InputSlotContract, Interface, NormalizedWidth, OutputSlot, OutputSlotContract, Produces, Shape,
    SimpleType, SlotId, SlotType, TimeEncoding, TypeKind,
};
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use strum::IntoEnumIterator;
use utils::{Result, unsupported_error};
use variables::prelude::VariableId;

/// What a UiNode is. Each variant's fields are what the user authored on it:
/// changing one recompiles the graph holding it.
#[derive(Clone, Debug, Hash, PartialEq, Serialize, Deserialize)]
pub enum UiNodeKind {
    /// Runs a scene of the project: a copy of a library entry, a scene the
    /// user imported, or another graph.
    Scene(SceneNode),
    /// One of its graph's inputs: what a graph placing it wires into the
    /// input, its default where it wires nothing. Its one output pin
    /// ([`PIN`]) gives it to the UiNodes inside.
    Input(InputDeclaration),
    /// One of the inputs every graph inherits from the graph placing it
    /// (its time, its date, its render size): what is wired into the pin
    /// playing it on the UiNode placing the graph, or else what that graph
    /// inherits in turn (`249-Role Parameters.md`). Its one output pin
    /// ([`PIN`]) gives it to the UiNodes inside.
    InheritedInput(InheritedInputDeclaration),
    /// One of its graph's outputs: what is wired into its one input pin
    /// ([`PIN`]).
    Output(OutputDeclaration),
    /// A value local to its graph, which its one output pin ([`PIN`])
    /// gives: live, never folded into code, so editing it never recompiles.
    Value(ValueDeclaration),
}

/// The id of the one pin of an Input or Output UiNode: its output pin, its
/// input pin. The same for every kind, so a kind replaced by another keeps
/// its wires.
pub const PIN: &str = "value";

#[derive(Clone, Debug, Hash, PartialEq, Serialize, Deserialize)]
pub struct SceneNode {
    pub scene: SceneId,
    /// The scene picked for each function slot of its scene
    /// (`slots::FunctionSlot`), which it calls: authored, so picking
    /// another recompiles. One its scene no longer declares stays, like a
    /// wire into a missing input.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub picks: BTreeMap<SlotId, SceneId>,
}

/// An input of a graph, as its Input UiNode declares it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InputDeclaration {
    /// What the wires and values of the graphs placing it name it by:
    /// minted from the label when it is made ([`mint_slot_id`]), and kept
    /// when the label changes.
    pub id: SlotId,
    pub label: String,
    pub slot_type: SlotType,
    /// Its default (`ValueMetadata::default_value`) and how its value is
    /// edited, as every scene's input declares them (`InputSlot`). `None`
    /// for an image, plugged with black where nothing is wired.
    pub editing_spec: Option<ValueMetadata>,
}

/// An inherited input of a graph, as its Time, Date or Render Size Input
/// UiNode reads it.
#[derive(Clone, Debug, Hash, PartialEq, Serialize, Deserialize)]
pub struct InheritedInputDeclaration {
    pub role: InheritedRole,
}

/// A value local to a graph, as its Value UiNode holds it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ValueDeclaration {
    pub label: String,
    pub slot_type: SlotType,
    /// How its value is edited, its value its default
    /// (`ValueMetadata::default_value`), as an Input's default is: what
    /// converting one into the other keeps. The editor writes it into the
    /// variable the graph reads it through; it is never compiled.
    // TODO(Slots) its value a field of its own once step 7's `EditingSpec`
    // replaces `ValueMetadata` and the default moves off it.
    pub editing_spec: ValueMetadata,
}

/// An output of a graph, as its Output UiNode declares it.
#[derive(Clone, Debug, Hash, PartialEq, Serialize, Deserialize)]
pub struct OutputDeclaration {
    /// As [`InputDeclaration::id`].
    pub id: SlotId,
    pub label: String,
    pub slot_type: SlotType,
}

/// Within a session: an editing spec by its serialized form, since its
/// floats have no `Hash`.
impl Hash for InputDeclaration {
    fn hash<H: Hasher>(&self, hasher: &mut H) {
        self.id.hash(hasher);
        self.label.hash(hasher);
        self.slot_type.hash(hasher);
        serde_json::to_string(&self.editing_spec).ok().hash(hasher);
    }
}

/// Not its editing spec, so not its value: compilation reads neither, so
/// editing them recompiles nothing (the editor's compile key, and the
/// source hash of the graph scene holding it).
impl Hash for ValueDeclaration {
    fn hash<H: Hasher>(&self, hasher: &mut H) {
        self.label.hash(hasher);
        self.slot_type.hash(hasher);
    }
}

impl UiNodeKind {
    /// The project's scenes it runs: the one it places, and those picked
    /// for its function slots.
    pub fn scenes(&self) -> Vec<SceneId> {
        match self {
            UiNodeKind::Scene(node) => std::iter::once(node.scene)
                .chain(node.picks.values().copied())
                .collect(),
            UiNodeKind::Input(_)
            | UiNodeKind::InheritedInput(_)
            | UiNodeKind::Output(_)
            | UiNodeKind::Value(_) => Vec::new(),
        }
    }

    /// The id of the input or output of its graph it declares; `None` for
    /// a UiNode placing a scene, reading an inherited input or holding a
    /// value.
    pub fn slot_id(&self) -> Option<&SlotId> {
        match self {
            UiNodeKind::Scene(_) | UiNodeKind::InheritedInput(_) | UiNodeKind::Value(_) => None,
            UiNodeKind::Input(input) => Some(&input.id),
            UiNodeKind::Output(output) => Some(&output.id),
        }
    }

    /// The same UiNode, the id it declares minted again from its label when
    /// `taken` holds it: what pasting it beside itself does.
    pub fn with_slot_id_not_in(mut self, taken: &[SlotId]) -> Self {
        let (id, label) = match &mut self {
            UiNodeKind::Scene(_) | UiNodeKind::InheritedInput(_) | UiNodeKind::Value(_) => {
                return self;
            }
            UiNodeKind::Input(input) => (&mut input.id, &input.label),
            UiNodeKind::Output(output) => (&mut output.id, &output.label),
        };
        if taken.contains(id) {
            *id = mint_slot_id(label, taken);
        }
        self
    }

    /// The scene it places; `None` for a UiNode of the graph's own.
    pub fn scene(&self) -> Option<SceneId> {
        match self {
            UiNodeKind::Scene(node) => Some(node.scene),
            UiNodeKind::Input(_)
            | UiNodeKind::InheritedInput(_)
            | UiNodeKind::Output(_)
            | UiNodeKind::Value(_) => None,
        }
    }

    /// The same UiNode, running the scenes `rename` maps its own to: what
    /// moving it to another project does, where the scenes have other ids.
    pub fn with_scenes_renamed(mut self, rename: impl Fn(SceneId) -> SceneId) -> Self {
        match &mut self {
            UiNodeKind::Scene(node) => {
                node.scene = rename(node.scene);
                for picked in node.picks.values_mut() {
                    *picked = rename(*picked);
                }
            }
            UiNodeKind::Input(_)
            | UiNodeKind::InheritedInput(_)
            | UiNodeKind::Output(_)
            | UiNodeKind::Value(_) => {}
        }
        self
    }

    /// The pins of a UiNode of the graph's own, as the interface of a scene
    /// it would place: an Output's one input, the one output of the
    /// others, each [`PIN`]. `None` for a UiNode placing a scene, whose
    /// pins are that scene's.
    pub fn own_interface(&self) -> Option<Result<Interface>> {
        let giving = |output: Result<OutputSlot>| {
            output.map(|output| Interface {
                inputs: Vec::new(),
                outputs: vec![output],
                functions: Vec::new(),
            })
        };
        match self {
            UiNodeKind::Scene(_) => None,
            UiNodeKind::Input(input) => Some(giving(input.pin())),
            UiNodeKind::InheritedInput(input) => Some(giving(Ok(input.pin()))),
            UiNodeKind::Value(value) => Some(giving(value.pin())),
            UiNodeKind::Output(output) => Some(output.pin().map(|input| Interface {
                inputs: vec![input],
                outputs: Vec::new(),
                functions: Vec::new(),
            })),
        }
    }

    /// The editing spec of what it gives with nothing wired into its graph:
    /// a Value's, its value its default, or an Input's. `None` for the
    /// other kinds, and for an Input of an image.
    pub fn editing_spec(&self) -> Option<&ValueMetadata> {
        match self {
            UiNodeKind::Value(value) => Some(&value.editing_spec),
            UiNodeKind::Input(input) => input.editing_spec.as_ref(),
            UiNodeKind::Scene(_) | UiNodeKind::InheritedInput(_) | UiNodeKind::Output(_) => None,
        }
    }

    /// A Value UiNode as the Input of its graph whose default is its value,
    /// minted an id none of `taken` is; an Input as the Value of its
    /// default. `None` for the other kinds, and for an Input with no
    /// default (an image). Its one pin keeps its id ([`PIN`]), so its wires
    /// hold.
    pub fn converted(&self, taken: &[SlotId]) -> Option<UiNodeKind> {
        match self {
            UiNodeKind::Value(value) => Some(UiNodeKind::Input(InputDeclaration {
                id: mint_slot_id(&value.label, taken),
                label: value.label.clone(),
                slot_type: value.slot_type.clone(),
                editing_spec: Some(value.editing_spec.clone()),
            })),
            UiNodeKind::Input(input) => Some(UiNodeKind::Value(ValueDeclaration {
                label: input.label.clone(),
                slot_type: input.slot_type.clone(),
                editing_spec: input.editing_spec.clone()?,
            })),
            UiNodeKind::Scene(_) | UiNodeKind::InheritedInput(_) | UiNodeKind::Output(_) => None,
        }
    }
}

impl InheritedInputDeclaration {
    /// The output pin of its UiNode.
    fn pin(&self) -> OutputSlot {
        let mut pin = OutputSlot::new(OutputSlotContract::new(
            pin_id(),
            self.role.simple_type(),
            Produces::Fixed(self.role.driver_encoding()),
        ));
        pin.label = Some(inherited_input_name(&self.role));
        pin
    }
}

impl ValueDeclaration {
    /// The variable its graph reads its value through: scoped by its
    /// UiNode's `instance_label`, as an unwired pin's is.
    pub fn variable(&self, instance_label: &str) -> VariableId {
        variable_id_of_unwired_pin(instance_label, &self.label, PIN)
    }

    /// The output pin of its UiNode.
    fn pin(&self) -> Result<OutputSlot> {
        let simple = simple_type(&self.slot_type)?;
        let mut pin = OutputSlot::new(OutputSlotContract::new(
            pin_id(),
            simple.clone(),
            produces(simple)?,
        ));
        pin.label = Some(self.label.clone());
        Ok(pin)
    }
}

impl SceneNode {
    /// Placing `scene`, no scene picked yet.
    pub fn new(scene: SceneId) -> Self {
        Self {
            scene,
            picks: BTreeMap::new(),
        }
    }
}

impl InputDeclaration {
    /// The input of the graph's interface.
    pub fn slot(&self) -> Result<InputSlot> {
        let simple = simple_type(&self.slot_type)?;
        let mut slot = InputSlot::new(InputSlotContract::new(
            self.id.clone(),
            simple.clone(),
            accepts(simple)?,
        ));
        slot.label = Some(self.label.clone());
        slot.editing_spec = self.editing_spec.clone();
        Ok(slot)
    }

    /// The output pin of its UiNode.
    fn pin(&self) -> Result<OutputSlot> {
        let simple = simple_type(&self.slot_type)?;
        let mut pin = OutputSlot::new(OutputSlotContract::new(
            pin_id(),
            simple.clone(),
            produces(simple)?,
        ));
        pin.label = Some(self.label.clone());
        Ok(pin)
    }
}

impl OutputDeclaration {
    /// The output of the graph's interface.
    pub fn slot(&self) -> Result<OutputSlot> {
        let simple = simple_type(&self.slot_type)?;
        let mut slot = OutputSlot::new(OutputSlotContract::new(
            self.id.clone(),
            simple.clone(),
            produces(simple)?,
        ));
        slot.label = Some(self.label.clone());
        Ok(slot)
    }

    /// The input pin of its UiNode.
    fn pin(&self) -> Result<InputSlot> {
        let simple = simple_type(&self.slot_type)?;
        let mut pin = InputSlot::new(InputSlotContract::new(
            pin_id(),
            simple.clone(),
            accepts(simple)?,
        ));
        pin.label = Some(self.label.clone());
        Ok(pin)
    }
}

/// An id for a new input or output labelled `label`, which none of `taken`
/// (the graph's other inputs' and outputs') is: a parent's wires and values
/// name it by this, so it is minted once and kept across renames. Read from
/// the label, so a predicate's inputs find a Table's columns of the same
/// name (`FunctionConstraint::OnRow`).
pub fn mint_slot_id(label: &str, taken: &[SlotId]) -> SlotId {
    let minted = SlotId::normalized_distinct([label], taken);
    minted
        .into_iter()
        .next()
        .unwrap_or_else(|| SlotId::normalized_from(label))
}

/// The UiNodes of a graph's own the user places, each by the name it is
/// picked by: a Value per value type, named by it ("Number"); an Input per
/// value type and Image ("Number Input"), then the inherited inputs ("Time
/// Input"); an Output per value type and Image ("Number Output"). Each
/// Input, Output and Value labelled by its type, its default the type's.
pub fn graph_ui_nodes() -> Vec<(String, UiNodeKind)> {
    let values = value_types();
    let mut nodes: Vec<(String, UiNodeKind)> = values
        .iter()
        .map(|(kind, slot_type, editing_spec)| {
            let value = ValueDeclaration {
                label: kind.label().to_owned(),
                slot_type: slot_type.clone(),
                editing_spec: editing_spec.clone(),
            };
            (kind.label().to_owned(), UiNodeKind::Value(value))
        })
        .collect();
    let value_inputs = values
        .iter()
        // "Date Input" is the inherited one: the date the scene is shown at.
        .filter(|(kind, _, _)| *kind != TypeKind::Date)
        .map(|(kind, slot_type, editing_spec)| {
            (kind.label(), slot_type.clone(), Some(editing_spec.clone()))
        })
        .chain(std::iter::once(("Image", SlotType::IMAGE, None)));
    for (label, slot_type, editing_spec) in value_inputs {
        let input = InputDeclaration {
            id: SlotId::normalized_from(label),
            label: label.to_owned(),
            slot_type,
            editing_spec,
        };
        nodes.push((format!("{label} Input"), UiNodeKind::Input(input)));
    }
    for role in [
        InheritedRole::Clock(ClockRole::CurrentTime),
        InheritedRole::CurrentDate,
        InheritedRole::render_size(),
    ] {
        let name = format!("{} Input", inherited_input_name(&role));
        let input = InheritedInputDeclaration { role };
        nodes.push((name, UiNodeKind::InheritedInput(input)));
    }
    let outputs = values
        .iter()
        .map(|(kind, slot_type, _)| (kind.label(), slot_type.clone()))
        .chain(std::iter::once(("Image", SlotType::IMAGE)));
    for (label, slot_type) in outputs {
        let output = OutputDeclaration {
            id: SlotId::normalized_from(label),
            label: label.to_owned(),
            slot_type,
        };
        nodes.push((format!("{label} Output"), UiNodeKind::Output(output)));
    }
    nodes
}

/// What the user reads an inherited input as: "Time", "Render Size".
pub fn inherited_input_name(role: &InheritedRole) -> String {
    match role {
        InheritedRole::Clock(ClockRole::CurrentTime) => "Time".to_owned(),
        InheritedRole::CurrentDate => "Date".to_owned(),
        InheritedRole::RenderSize { .. } => "Render Size".to_owned(),
        InheritedRole::Clock(
            ClockRole::FrameDelta
            | ClockRole::FrameIndex
            | ClockRole::FrameRate
            | ClockRole::TimeJump,
        )
        | InheritedRole::TickProgress
        | InheritedRole::OutputEncoding => role.slot_id().to_string(),
    }
}

/// Each type a graph's input, output or value may be of, and the editing
/// spec it starts with: every kind a value of which is held in a form
/// known (`single_encoding`) and needs nothing more to be edited (unlike
/// an enum's options), a colour with its alpha, as a colour value holds it.
fn value_types() -> Vec<(TypeKind, SlotType, ValueMetadata)> {
    TypeKind::iter()
        .filter_map(|kind| {
            let simple = SimpleType::single(kind);
            [simple.clone(), simple.with_alpha()]
                .into_iter()
                .find_map(|simple| {
                    single_encoding(&simple).ok()?;
                    let slot_type = SlotType::Simple(simple);
                    let editing_spec = DataType::Slot(slot_type.clone()).default_metadata()?;
                    Some((kind, slot_type, editing_spec))
                })
        })
        .collect()
}

#[expect(clippy::unwrap_used, reason = "a constant following the id convention")]
fn pin_id() -> SlotId {
    SlotId::new(PIN).unwrap()
}

/// What an input or output of a graph carries: one type, not yet a Bundle.
fn simple_type(slot_type: &SlotType) -> Result<&SimpleType> {
    slot_type.as_simple().ok_or_else(|| {
        unsupported_error!("an input or output of a graph that is a Bundle ({slot_type})")
    })
}

/// What a graph's input of type `simple` accepts: a value in the 64-bit
/// form the CPU holds values in, an image in a float encoding in linear
/// light (`float_encoding`). What arrives in another is converted at the
/// call.
fn accepts(simple: &SimpleType) -> Result<Accepts> {
    Ok(Accepts::only(encoding(simple)?))
}

/// What a graph's output of type `simple` produces: a value as [`accepts`]
/// takes it, an image in whatever encoding reaches its Output UiNode, which
/// the data carries.
fn produces(simple: &SimpleType) -> Result<Produces> {
    Ok(match simple.shape() {
        Shape::Image => Produces::AtRuntime,
        _ => Produces::Fixed(encoding(simple)?),
    })
}

fn encoding(simple: &SimpleType) -> Result<Encoding> {
    match simple.shape() {
        Shape::Single => single_encoding(simple),
        Shape::Image => float_encoding(simple),
        shape => Err(unsupported_error!(
            "an input or output of a graph of shape {shape:?}"
        )),
    }
}

/// The 64-bit form the CPU holds one value of `simple` in: a Table's
/// column's (`SimpleType::column_encoding`), or for a few kinds no column
/// holds yet, the one their values are held in. Errs on the others.
// TODO(Slots) every kind, once each has the form its values are held in
// (a unit, a space), which the kinds of a column will want too.
fn single_encoding(simple: &SimpleType) -> Result<Encoding> {
    match simple.kind() {
        TypeKind::Color => Ok(ColorValue::ENCODING),
        TypeKind::Normalized => Ok(Encoding::Normalized(NormalizedWidth::F64)),
        TypeKind::TimePoint => Ok(Encoding::TimePoint(TimeEncoding::NanosecondsI64)),
        TypeKind::Duration => Ok(Encoding::Duration(TimeEncoding::NanosecondsI64)),
        TypeKind::Date => Ok(Encoding::Date),
        _ => simple.column_encoding(),
    }
}

/// A float encoding of an image of `simple`, in linear light: what a
/// conversion writes where its reader lists nothing.
pub(crate) fn float_encoding(simple: &SimpleType) -> Result<Encoding> {
    let alpha = if simple.wrappers().with_alpha {
        AlphaEncoding::Premultiplied
    } else {
        AlphaEncoding::Opaque
    };
    match simple.kind() {
        kind @ (TypeKind::Color | TypeKind::SdrColor) => {
            Encoding::color(kind, ColorSpace::LinearSrgb, alpha, NormalizedWidth::F16)
        }
        TypeKind::Normalized => Ok(Encoding::Normalized(NormalizedWidth::F16)),
        TypeKind::Number => Ok(Encoding::Number(FloatWidth::F16)),
        kind => Err(unsupported_error!(
            "an image of {kind:?} in a float encoding"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each UiNode the menu offers has its pins, and a name of its own: a
    /// value type the graph format cannot declare is not offered.
    #[test]
    fn each_graph_ui_node_has_its_pins_and_a_name_of_its_own() {
        let nodes = graph_ui_nodes();
        let mut names: Vec<&str> = nodes.iter().map(|(name, _)| name.as_str()).collect();
        for (name, kind) in &nodes {
            let interface = kind.own_interface().unwrap();
            assert!(interface.is_ok(), "{name}");
        }
        for name in [
            "Number",
            "Number Input",
            "Image Input",
            "Time Input",
            "Image Output",
        ] {
            assert!(names.contains(&name), "{name}");
        }
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count);
    }
}
