//! What a UiNode of the graph format is: the call of a scene, one of its
//! graph's own inputs or outputs, which make the graph's interface
//! (`graph_scene`), or a value local to its graph. What the document stores
//! of it, and what the lowering matches on.

use compiler::variable_id_of_unwired_pin;
use runtime::operations::prelude::DataType;
use scene_format::SceneId;
use serde::{Deserialize, Serialize};
use slots::prelude::ValueMetadata;
use slots::{
    Accepts, AlphaEncoding, ClockRole, ColorSpace, Encoding, FloatWidth, InheritedRole, InputSlot,
    InputSlotContract, Interface, NormalizedWidth, OutputSlot, OutputSlotContract, Produces, Shape,
    SimpleType, SlotId, SlotType, TypeKind,
};
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::sync::LazyLock;
use strum::IntoEnumIterator;
use utils::{Result, unsupported_error};
use variables::prelude::VariableId;

/// What a UiNode is. Each variant's fields are what the user authored on it:
/// changing one recompiles the graph holding it, but a Value's value (see
/// `ValueDeclaration`'s `Hash`).
#[derive(Clone, Debug, Hash, PartialEq, Serialize, Deserialize)]
pub enum UiNodeKind {
    /// Runs a scene of the project: a copy of a library entry, a scene the
    /// user imported, or another graph.
    Scene(SceneCall),
    /// One of its graph's inputs: what a graph placing it wires into the
    /// input, its default where it wires nothing. Its one output pin
    /// ([`OWN_UI_NODE_PIN`]) gives it to the UiNodes inside.
    Input(InputDeclaration),
    /// One of the inputs every graph inherits from the graph placing it
    /// (its time, its date, its render size): what is wired into the pin
    /// playing it on the UiNode placing the graph, or else what that graph
    /// inherits in turn (`249-Role Parameters.md`). Its one output pin
    /// ([`OWN_UI_NODE_PIN`]) gives it to the UiNodes inside.
    InheritedInput(InheritedInputDeclaration),
    /// One of its graph's outputs: what is wired into its one input pin
    /// ([`OWN_UI_NODE_PIN`]).
    Output(OutputDeclaration),
    /// A value local to its graph, which its one output pin
    /// ([`OWN_UI_NODE_PIN`]) gives: live, never folded into code, so editing
    /// it never recompiles.
    Value(ValueDeclaration),
}

/// The id of the one pin of every UiNode of the graph's own: an Output's
/// input pin, the output pin of the others. The same for every kind, so a
/// kind replaced by another keeps its wires.
pub const OWN_UI_NODE_PIN: &str = "value";

#[derive(Clone, Debug, Hash, PartialEq, Serialize, Deserialize)]
pub struct SceneCall {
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
    /// minted from the label when it is made (`SlotId::normalized_not_in`
    /// the graph's other inputs' and outputs'), and kept when the label
    /// changes. Read from the label, so a predicate's inputs find a Table's
    /// columns of the same name (`FunctionConstraint::OnRow`).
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

/// Session-only: hashes the editing spec through its `Debug` form, its
/// floats having no `Hash`.
impl Hash for InputDeclaration {
    fn hash<H: Hasher>(&self, hasher: &mut H) {
        let Self {
            id,
            label,
            slot_type,
            editing_spec,
        } = self;
        id.hash(hasher);
        label.hash(hasher);
        slot_type.hash(hasher);
        format!("{editing_spec:?}").hash(hasher);
    }
}

/// Leaves out the editing spec, which compilation never reads, so editing
/// the value changes no hash. See `267-Values and the Scene Output.md`.
impl Hash for ValueDeclaration {
    fn hash<H: Hasher>(&self, hasher: &mut H) {
        let Self {
            label,
            slot_type,
            editing_spec: _,
        } = self;
        label.hash(hasher);
        slot_type.hash(hasher);
    }
}

impl UiNodeKind {
    /// The project's scenes it runs: the one it places, and those picked
    /// for its function slots.
    pub fn scenes(&self) -> Vec<SceneId> {
        self.as_scene_call()
            .into_iter()
            .flat_map(|call| std::iter::once(call.scene).chain(call.picks.values().copied()))
            .collect()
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
            *id = SlotId::normalized_not_in(label, taken);
        }
        self
    }

    /// The scene it places; `None` for a UiNode of the graph's own.
    pub fn scene(&self) -> Option<SceneId> {
        self.as_scene_call().map(|call| call.scene)
    }

    /// The call it is; `None` for a UiNode of the graph's own.
    pub fn as_scene_call(&self) -> Option<&SceneCall> {
        let UiNodeKind::Scene(call) = self else {
            return None;
        };
        Some(call)
    }

    /// The output it declares; `None` for the other kinds.
    pub fn as_output(&self) -> Option<&OutputDeclaration> {
        let UiNodeKind::Output(output) = self else {
            return None;
        };
        Some(output)
    }

    /// The same UiNode, running the scenes `rename` maps its own to: what
    /// moving it to another project does, where the scenes have other ids.
    pub fn with_scenes_renamed(mut self, rename: impl Fn(SceneId) -> SceneId) -> Self {
        match &mut self {
            UiNodeKind::Scene(call) => {
                call.scene = rename(call.scene);
                for picked in call.picks.values_mut() {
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
    /// others, each [`OWN_UI_NODE_PIN`]. `None` for a UiNode placing a
    /// scene, whose pins are that scene's.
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
            UiNodeKind::Input(input) => Some(giving(input.ui_node_pin())),
            UiNodeKind::InheritedInput(input) => Some(giving(Ok(input.ui_node_pin()))),
            UiNodeKind::Value(value) => Some(giving(value.ui_node_pin())),
            UiNodeKind::Output(output) => Some(output.ui_node_pin().map(|input| Interface {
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
    /// minted an id none of `taken` is; `None` for the other kinds. Its one
    /// pin keeps its id ([`OWN_UI_NODE_PIN`]), so its wires hold.
    pub fn to_input(&self, taken: &[SlotId]) -> Option<UiNodeKind> {
        let UiNodeKind::Value(value) = self else {
            return None;
        };
        Some(UiNodeKind::Input(InputDeclaration {
            id: SlotId::normalized_not_in(&value.label, taken),
            label: value.label.clone(),
            slot_type: value.slot_type.clone(),
            editing_spec: Some(value.editing_spec.clone()),
        }))
    }

    /// An Input UiNode as the Value of its default; `None` for the other
    /// kinds, and for an Input with no default (an image). Its one pin
    /// keeps its id, so its wires hold.
    pub fn to_local_value(&self) -> Option<UiNodeKind> {
        let UiNodeKind::Input(input) = self else {
            return None;
        };
        Some(UiNodeKind::Value(ValueDeclaration {
            label: input.label.clone(),
            slot_type: input.slot_type.clone(),
            editing_spec: input.editing_spec.clone()?,
        }))
    }
}

impl InheritedInputDeclaration {
    fn ui_node_pin(&self) -> OutputSlot {
        let mut pin = OutputSlot::new(OutputSlotContract::new(
            own_ui_node_pin_id(),
            self.role.simple_type(),
            Produces::Fixed(self.role.driver_encoding()),
        ));
        pin.label = Some(self.role.label().to_owned());
        pin
    }
}

impl ValueDeclaration {
    /// The variable its graph reads its value through
    /// ([`own_ui_node_variable`]).
    pub fn variable(&self, instance_label: &str) -> VariableId {
        own_ui_node_variable(instance_label, &self.label)
    }

    fn ui_node_pin(&self) -> Result<OutputSlot> {
        output_slot(own_ui_node_pin_id(), &self.label, &self.slot_type)
    }
}

impl SceneCall {
    /// Placing `scene`, no scene picked yet.
    pub fn new(scene: SceneId) -> Self {
        Self {
            scene,
            picks: BTreeMap::new(),
        }
    }
}

impl InputDeclaration {
    pub fn interface_slot(&self) -> Result<InputSlot> {
        let mut slot = input_slot(self.id.clone(), &self.label, &self.slot_type)?;
        slot.editing_spec = self.editing_spec.clone();
        Ok(slot)
    }

    /// The variable its graph, shown on its own, reads its default through
    /// ([`own_ui_node_variable`]): the same as the Value it converts to.
    pub fn default_variable(&self, instance_label: &str) -> VariableId {
        own_ui_node_variable(instance_label, &self.label)
    }

    fn ui_node_pin(&self) -> Result<OutputSlot> {
        output_slot(own_ui_node_pin_id(), &self.label, &self.slot_type)
    }
}

impl OutputDeclaration {
    pub fn interface_slot(&self) -> Result<OutputSlot> {
        output_slot(self.id.clone(), &self.label, &self.slot_type)
    }

    fn ui_node_pin(&self) -> Result<InputSlot> {
        input_slot(own_ui_node_pin_id(), &self.label, &self.slot_type)
    }
}

/// The variable a graph reads the value of its UiNode of its own labelled
/// `label`, of `instance_label`, through: scoped as an unwired pin's is,
/// so converting a Value to an Input and back keeps it.
fn own_ui_node_variable(instance_label: &str, label: &str) -> VariableId {
    variable_id_of_unwired_pin(instance_label, label, OWN_UI_NODE_PIN)
}

/// An input `id` of type `slot_type`, labelled `label`: an input of a
/// graph's interface, or the pin of its Output UiNode.
fn input_slot(id: SlotId, label: &str, slot_type: &SlotType) -> Result<InputSlot> {
    let simple = simple_type(slot_type)?;
    let mut slot = InputSlot::new(InputSlotContract::new(id, simple.clone(), accepts(simple)?));
    slot.label = Some(label.to_owned());
    Ok(slot)
}

/// An output `id` of type `slot_type`, labelled `label`: an output of a
/// graph's interface, or the pin of its Input or Value UiNode.
fn output_slot(id: SlotId, label: &str, slot_type: &SlotType) -> Result<OutputSlot> {
    let simple = simple_type(slot_type)?;
    let mut slot = OutputSlot::new(OutputSlotContract::new(
        id,
        simple.clone(),
        produces(simple)?,
    ));
    slot.label = Some(label.to_owned());
    Ok(slot)
}

/// A UiNode of a graph's own the user places, as the nodes menu offers it.
pub struct OwnUiNodeEntry {
    /// What a command names it by: "value.number", "input.image",
    /// "input.current_time". Stable, unlike its name.
    pub id: String,
    /// What the menu shows: "Number", "Image Input", "Time Input".
    pub name: String,
    pub kind: UiNodeKind,
}

/// The UiNodes of a graph's own the user places: a Value per value type,
/// named by it ("Number"); an Input per value type and Image ("Number
/// Input"), then the inherited inputs ("Time Input"); an Output per value
/// type and Image ("Number Output"). Each Input, Output and Value labelled
/// by its type, its default the type's. Built once.
pub fn own_ui_node_entries() -> &'static [OwnUiNodeEntry] {
    static ENTRIES: LazyLock<Vec<OwnUiNodeEntry>> = LazyLock::new(build_own_ui_node_entries);
    &ENTRIES
}

fn build_own_ui_node_entries() -> Vec<OwnUiNodeEntry> {
    let values = value_types();
    let mut entries: Vec<OwnUiNodeEntry> = values
        .iter()
        .map(|(kind, slot_type, editing_spec)| OwnUiNodeEntry {
            id: format!("value.{}", kind.id()),
            name: kind.label().to_owned(),
            kind: UiNodeKind::Value(ValueDeclaration {
                label: kind.label().to_owned(),
                slot_type: slot_type.clone(),
                editing_spec: editing_spec.clone(),
            }),
        })
        .collect();
    let value_inputs = values
        .iter()
        // "Date Input" is the inherited one: the date the scene is shown at.
        .filter(|(kind, _, _)| *kind != TypeKind::Date)
        .map(|(kind, slot_type, editing_spec)| {
            (Some(*kind), slot_type.clone(), Some(editing_spec.clone()))
        })
        .chain(std::iter::once((None, SlotType::IMAGE, None)));
    for (kind, slot_type, editing_spec) in value_inputs {
        let (id, label) = type_id_and_label(kind);
        entries.push(OwnUiNodeEntry {
            id: format!("input.{id}"),
            name: format!("{label} Input"),
            kind: UiNodeKind::Input(InputDeclaration {
                id: SlotId::normalized_from(label),
                label: label.to_owned(),
                slot_type,
                editing_spec,
            }),
        });
    }
    for role in [
        InheritedRole::Clock(ClockRole::CurrentTime),
        InheritedRole::CurrentDate,
        InheritedRole::render_size(),
    ] {
        entries.push(OwnUiNodeEntry {
            id: format!("input.{}", role.slot_id()),
            name: inherited_input_name(&role),
            kind: UiNodeKind::InheritedInput(InheritedInputDeclaration { role }),
        });
    }
    let outputs = values
        .iter()
        .map(|(kind, slot_type, _)| (Some(*kind), slot_type.clone()))
        .chain(std::iter::once((None, SlotType::IMAGE)));
    for (kind, slot_type) in outputs {
        let (id, label) = type_id_and_label(kind);
        entries.push(OwnUiNodeEntry {
            id: format!("output.{id}"),
            name: format!("{label} Output"),
            kind: UiNodeKind::Output(OutputDeclaration {
                id: SlotId::normalized_from(label),
                label: label.to_owned(),
                slot_type,
            }),
        });
    }
    entries
}

/// The entry of the UiNode of a graph's own whose
/// [`OwnUiNodeEntry::id`] is `id`.
pub fn own_ui_node(id: &str) -> Option<&'static OwnUiNodeEntry> {
    own_ui_node_entries().iter().find(|entry| entry.id == id)
}

/// What the UiNode reading the inherited input `role` is called: "Time
/// Input".
pub fn inherited_input_name(role: &InheritedRole) -> String {
    format!("{} Input", role.label())
}

/// The id and the label of the value type `kind`, or of an image for
/// `None`.
fn type_id_and_label(kind: Option<TypeKind>) -> (&'static str, &'static str) {
    match kind {
        Some(kind) => (kind.id(), kind.label()),
        None => ("image", "Image"),
    }
}

/// Each kind a graph's input, output or value may be: one with a
/// `SimpleType::value_encoding` and a default editing spec. A colour is
/// offered with its alpha.
fn value_types() -> Vec<(TypeKind, SlotType, ValueMetadata)> {
    TypeKind::iter()
        .filter_map(|kind| {
            let simple = SimpleType::single(kind);
            [simple.clone(), simple.with_alpha()]
                .into_iter()
                .find_map(|simple| {
                    simple.value_encoding().ok()?;
                    let slot_type = SlotType::Simple(simple);
                    let editing_spec = DataType::Slot(slot_type.clone()).default_metadata()?;
                    Some((kind, slot_type, editing_spec))
                })
        })
        .collect()
}

#[expect(clippy::unwrap_used, reason = "a constant following the id convention")]
pub(crate) fn own_ui_node_pin_id() -> SlotId {
    SlotId::new(OWN_UI_NODE_PIN).unwrap()
}

/// What an input or output of a graph carries: one type, not yet a Bundle.
fn simple_type(slot_type: &SlotType) -> Result<&SimpleType> {
    slot_type.as_simple().ok_or_else(|| {
        unsupported_error!("an input or output of a graph that is a Bundle ({slot_type})")
    })
}

/// What a graph's input of type `simple` accepts: a value in the 64-bit
/// form the CPU holds values in, an image in a float encoding in linear
/// light (`image_working_encoding`). What arrives in another is converted
/// at the call.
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
        Shape::Single => simple.value_encoding(),
        Shape::Image => image_working_encoding(simple),
        shape => Err(unsupported_error!(
            "an input or output of a graph of shape {shape:?}"
        )),
    }
}

/// A float encoding of an image of `simple`, in linear light: what a
/// conversion writes where its reader lists nothing.
pub(crate) fn image_working_encoding(simple: &SimpleType) -> Result<Encoding> {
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

    /// Each UiNode the menu offers has its pins, an id and a name of its
    /// own: a value type the graph format cannot declare is not offered.
    #[test]
    fn each_own_ui_node_has_its_pins_and_an_id_and_a_name_of_its_own() {
        let entries = own_ui_node_entries();
        for entry in entries {
            let interface = entry.kind.own_interface().unwrap();
            assert!(interface.is_ok(), "{}", entry.name);
            assert_eq!(
                own_ui_node(&entry.id).map(|found| &found.kind),
                Some(&entry.kind)
            );
        }
        for id in [
            "value.number",
            "input.number",
            "input.image",
            "input.current_time",
            "output.image",
        ] {
            assert!(own_ui_node(id).is_some(), "{id}");
        }
        let mut names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        let mut ids: Vec<&str> = entries.iter().map(|entry| entry.id.as_str()).collect();
        let count = entries.len();
        for listed in [&mut names, &mut ids] {
            listed.sort_unstable();
            listed.dedup();
            assert_eq!(listed.len(), count);
        }
    }

    /// Converting a Value to an Input and back keeps its variable, so the
    /// preview keeps the value it holds.
    #[test]
    fn a_value_converted_to_an_input_reads_the_same_variable() {
        let Some(UiNodeKind::Value(value)) = own_ui_node("value.number").map(|entry| &entry.kind)
        else {
            panic!("a Number Value is offered");
        };
        let Some(UiNodeKind::Input(input)) = UiNodeKind::Value(value.clone()).to_input(&[]) else {
            panic!("a Value converts to an Input");
        };
        assert_eq!(input.default_variable("n"), value.variable("n"));
    }

    /// Each conversion goes one way only: an Input is no Value to make an
    /// Input of, nor a Value an Input to make a Value of.
    #[test]
    fn each_conversion_goes_one_way() {
        let value = &own_ui_node("value.number").unwrap().kind;
        let input = &own_ui_node("input.number").unwrap().kind;
        assert!(value.to_local_value().is_none());
        assert!(input.to_input(&[]).is_none());
        assert!(value.to_input(&[]).is_some());
        assert!(input.to_local_value().is_some());
    }
}
