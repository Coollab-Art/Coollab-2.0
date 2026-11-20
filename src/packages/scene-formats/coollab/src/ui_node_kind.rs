//! What a UiNode of the graph format is: the call of a scene, or one of its
//! graph's own inputs or outputs, which make the graph's interface
//! (`graph_scene`). What the document stores of it, and what the lowering
//! matches on.

use scene_format::SceneId;
use serde::{Deserialize, Serialize};
use slots::prelude::ValueMetadata;
use slots::{
    Accepts, AlphaEncoding, ColorSpace, Encoding, FloatWidth, InputSlot, InputSlotContract,
    Interface, NormalizedWidth, OutputSlot, OutputSlotContract, Produces, Shape, SimpleType,
    SlotId, SlotType, TypeKind,
};
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use utils::{Result, unsupported_error};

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
    /// One of its graph's outputs: what is wired into its one input pin
    /// ([`PIN`]).
    Output(OutputDeclaration),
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

impl UiNodeKind {
    /// The project's scenes it runs: the one it places, and those picked
    /// for its function slots.
    pub fn scenes(&self) -> Vec<SceneId> {
        match self {
            UiNodeKind::Scene(node) => std::iter::once(node.scene)
                .chain(node.picks.values().copied())
                .collect(),
            UiNodeKind::Input(_) | UiNodeKind::Output(_) => Vec::new(),
        }
    }

    /// The id of the input or output of its graph it declares; `None` for
    /// a UiNode placing a scene.
    pub fn slot_id(&self) -> Option<&SlotId> {
        match self {
            UiNodeKind::Scene(_) => None,
            UiNodeKind::Input(input) => Some(&input.id),
            UiNodeKind::Output(output) => Some(&output.id),
        }
    }

    /// The same UiNode, the id it declares minted again from its label when
    /// `taken` holds it: what pasting it beside itself does.
    pub fn with_slot_id_not_in(mut self, taken: &[SlotId]) -> Self {
        let (id, label) = match &mut self {
            UiNodeKind::Scene(_) => return self,
            UiNodeKind::Input(input) => (&mut input.id, &input.label),
            UiNodeKind::Output(output) => (&mut output.id, &output.label),
        };
        if taken.contains(id) {
            *id = mint_slot_id(label, taken);
        }
        self
    }

    /// The scene it places; `None` for an Input or an Output.
    pub fn scene(&self) -> Option<SceneId> {
        match self {
            UiNodeKind::Scene(node) => Some(node.scene),
            UiNodeKind::Input(_) | UiNodeKind::Output(_) => None,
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
            UiNodeKind::Input(_) | UiNodeKind::Output(_) => {}
        }
        self
    }

    /// The pins of an Input or an Output UiNode, as the interface of a scene
    /// it would place: an Input's one output, an Output's one input, each
    /// [`PIN`]. `None` for a UiNode placing a scene, whose pins are that
    /// scene's.
    pub fn own_interface(&self) -> Option<Result<Interface>> {
        match self {
            UiNodeKind::Scene(_) => None,
            UiNodeKind::Input(input) => Some(input.pin().map(|output| Interface {
                inputs: Vec::new(),
                outputs: vec![output],
                functions: Vec::new(),
            })),
            UiNodeKind::Output(output) => Some(output.pin().map(|input| Interface {
                inputs: vec![input],
                outputs: Vec::new(),
                functions: Vec::new(),
            })),
        }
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
        Shape::Single => simple.column_encoding(),
        Shape::Image => float_encoding(simple),
        shape => Err(unsupported_error!(
            "an input or output of a graph of shape {shape:?}"
        )),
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
