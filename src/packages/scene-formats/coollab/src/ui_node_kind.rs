//! What a UiNode of the graph format is: the call of a scene, one of its
//! graph's own inputs or outputs, which make the graph's interface
//! (`graph_scene`), or a value local to its graph - and in a particle scene
//! (`particle_scene`), a particle rule, the population of its particles or a
//! spawner of a particle per row of a Table.
//! What the document stores of it, and what the lowering matches on.

use crate::RuleId;
use runtime::operations::prelude::DataType;
use runtime::{NodeId, ValueKey};
use scene_format::SceneId;
use serde::{Deserialize, Serialize};
use slots::prelude::Value;
use slots::{
    AcceptedRange, Accepts, AlphaEncoding, AlphaRemoval, ArchetypePart, BundleContract, ClockRole, ColorAccepts,
    ColorParts, ColorRange, ColorSpace, ColorStorage, EditingSpec, Encoding, FloatWidth,
    InheritedRole, InputSlot, InputSlotContract, Interface, NormalizedWidth, OutputSlot,
    OutputSlotContract, Part, Produces, RadianceParts, RadianceToColor, RadianceUnit, Shape,
    Role, SimpleType, SlotId, SlotPath, SlotType, TypeKind,
};
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::LazyLock;
use strum::IntoEnumIterator;
use utils::{Result, unsupported_error};

/// What a UiNode is. Each variant's fields are what the user authored on it:
/// changing one recompiles the graph holding it, except an editing spec,
/// which only re-derives its interface ([`Self::interface_only_hash`]). Not the value
/// a Value holds, nor an Input's default: each is the value set on an input
/// of its own no wire feeds ([`VALUE_INPUT`]), kept with the values set on
/// any UiNode's inputs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum UiNodeKind {
    /// Runs a scene of the project: a copy of a library entry, a scene the
    /// user imported, or another graph.
    Scene(SceneCall),
    /// One of its graph's inputs: what a graph placing it wires into the
    /// input, or sets on it. Its one output pin ([`GRAPH_UI_NODE_PIN`]) gives it
    /// to the UiNodes inside; shown on its own, its graph gives the default
    /// set on its input [`VALUE_INPUT`], which placing the graph copies
    /// onto the UiNode placing it.
    Input(InputDeclaration),
    /// One of the inputs every graph inherits from the graph placing it
    /// (its time, its date, its render size): what is wired into the pin
    /// playing it on the UiNode placing the graph, or else what that graph
    /// inherits in turn (`249-Role Parameters.md`). Its one output pin
    /// ([`GRAPH_UI_NODE_PIN`]) gives it to the UiNodes inside.
    InheritedInput(InheritedInputDeclaration),
    /// One of its graph's outputs: what is wired into its one input pin
    /// ([`GRAPH_UI_NODE_PIN`]).
    Output(OutputDeclaration),
    /// A value local to its graph, the one set on its input
    /// [`VALUE_INPUT`], which its one output pin ([`GRAPH_UI_NODE_PIN`])
    /// gives: live, never folded into code, so editing it never recompiles.
    Value(ValueDeclaration),
    /// A particle rule of the project, which a particle scene compiles into
    /// its system: an entry, but no scene. Only in a particle scene.
    Rule(RuleCall),
    /// "Particles from Table": the particles of a particle scene are the
    /// rows of the Table wired into its one input pin
    /// ([`GRAPH_UI_NODE_PIN`]), a fixed population. Only in a particle scene.
    Population(PopulationDeclaration),
    /// "Spawn from Table": a spawner giving birth, at each frame, to a
    /// particle per row of the Table wired into its one input pin
    /// ([`GRAPH_UI_NODE_PIN`]), each column playing a role its starting value
    /// of that attribute. Only in a particle scene.
    // TODO(Particles) fireworks in the editor: another particle scene's deaths Table wired into it,
    // once a scene takes a Table input - no Input UiNode holds a Table yet.
    TableSpawner(TableSpawnerDeclaration),
}

/// The id of the one pin of every UiNode of the graph's own: an Output's
/// input pin, the output pin of the others. The same for every kind, so a
/// kind replaced by another keeps its wires.
pub const GRAPH_UI_NODE_PIN: &str = "value";

/// The id of the input of a Value UiNode, its value, and of an Input UiNode
/// of a value, its default: no wire feeds it (`Feeding::ValueOnly`), the
/// Inspector sets it. The same for both, so converting one into the other
/// keeps it.
pub const VALUE_INPUT: &str = "own_value";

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

/// The kinds of scene a user authors as a graph of UiNodes: what decides
/// which UiNodes it may hold, and how it compiles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, strum::EnumIter)]
#[serde(rename_all = "snake_case")]
pub enum AuthoredSceneKind {
    /// A node graph (`GraphScene`), its Output UiNodes its outputs.
    Graph,
    /// A particle system (`ParticleScene`), its outputs implicit.
    Particles,
}

impl AuthoredSceneKind {
    /// What the user reads it as.
    pub fn label(self) -> &'static str {
        match self {
            AuthoredSceneKind::Graph => "Node graph",
            AuthoredSceneKind::Particles => "Particles",
        }
    }
}

/// What a node graph scene is made from: the Input and Output UiNodes playing
/// its archetype's parts, locked for its whole life. Nothing stores it: the
/// parts its UiNodes play say what the scene is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema, strum::EnumIter)]
#[serde(rename_all = "snake_case")]
pub enum GraphTemplate {
    ImageGenerator,
    ImageModifier,
    ImageTransition,
    ImageBlend,
}

impl GraphTemplate {
    /// What the user reads it as: "Image transition".
    pub fn label(self) -> &'static str {
        match self {
            GraphTemplate::ImageGenerator => "Image generator",
            GraphTemplate::ImageModifier => "Image modifier",
            GraphTemplate::ImageTransition => "Image transition",
            GraphTemplate::ImageBlend => "Image blend",
        }
    }

    /// The UiNodes it makes, inputs first, each playing its part.
    pub fn ui_nodes(self) -> Vec<UiNodeKind> {
        use ArchetypePart as Part;
        let image = SlotType::RADIANCE_IMAGE;
        let progress = SlotType::single(TypeKind::Normalized);
        let (inputs, output): (Vec<(&str, SlotType, Part)>, Part) = match self {
            GraphTemplate::ImageGenerator => (Vec::new(), Part::GeneratorOutput),
            GraphTemplate::ImageModifier => {
                (vec![("Image", image.clone(), Part::ModifierInput)], Part::ModifierOutput)
            }
            GraphTemplate::ImageTransition => (
                vec![
                    ("From", image.clone(), Part::TransitionFrom),
                    ("To", image.clone(), Part::TransitionTo),
                    ("Progress", progress, Part::TransitionProgress),
                ],
                Part::TransitionOutput,
            ),
            GraphTemplate::ImageBlend => (
                vec![
                    ("Over", image.clone(), Part::BlendOver),
                    ("Under", image.clone(), Part::BlendUnder),
                ],
                Part::BlendOutput,
            ),
        };
        let mut taken: Vec<SlotId> = Vec::new();
        let mut mint = |label: &str| {
            let id = SlotId::normalized_not_in(label, &taken);
            taken.push(id.clone());
            id
        };
        let mut ui_nodes: Vec<UiNodeKind> = (inputs.into_iter())
            .map(|(label, slot_type, part)| {
                UiNodeKind::Input(InputDeclaration {
                    id: mint(label),
                    label: label.to_owned(),
                    slot_type,
                    editing_spec: EditingSpec::default(),
                    archetype_part: Some(part),
                })
            })
            .collect();
        ui_nodes.push(UiNodeKind::Output(OutputDeclaration {
            id: mint("Image"),
            label: "Image".to_owned(),
            slot_type: image,
            archetype_part: Some(output),
        }));
        ui_nodes
    }
}

/// A particle rule placed in a particle scene, by the project's entry
/// holding it.
#[derive(Clone, Debug, Hash, PartialEq, Serialize, Deserialize)]
pub struct RuleCall {
    pub entry: RuleId,
}

/// What an entry of a project or a library is placed as: a scene, run by a
/// [`SceneCall`], or a particle rule, placed by a [`RuleCall`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    Scene,
    Rule,
}

impl EntryKind {
    /// The UiNode placing the project's entry `entry`, of this kind.
    pub fn placed_as(self, entry: SceneId) -> UiNodeKind {
        match self {
            EntryKind::Scene => UiNodeKind::Scene(SceneCall::new(entry)),
            EntryKind::Rule => UiNodeKind::Rule(RuleCall {
                entry: RuleId::of_entry(entry),
            }),
        }
    }

    /// Whether a scene of `kind` may hold a UiNode placing an entry of this
    /// kind - a rule only a particle scene: what
    /// [`UiNodeKind::may_be_placed_in`] answers for one.
    pub fn may_be_placed_in(self, kind: AuthoredSceneKind) -> bool {
        match self {
            EntryKind::Scene => true,
            EntryKind::Rule => kind == AuthoredSceneKind::Particles,
        }
    }
}

/// The population of a particle scene's particles: nothing authored on it
/// but its wire.
#[derive(Clone, Debug, Hash, PartialEq, Serialize, Deserialize)]
pub struct PopulationDeclaration {}

/// A spawner of a particle scene's particles from a Table: nothing authored
/// on it but its wire.
#[derive(Clone, Debug, Hash, PartialEq, Serialize, Deserialize)]
pub struct TableSpawnerDeclaration {}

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
    /// How the values of the input it declares are edited, by the graphs
    /// placing it and by its own default's widget.
    pub editing_spec: EditingSpec,
    /// The part of its graph's archetype it plays, set by the template the
    /// graph was made from and never changed: it locks the UiNode
    /// ([`UiNodeKind::is_locked`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archetype_part: Option<ArchetypePart>,
}

/// An inherited input of a graph, as its Time, Date or Render Size Input
/// UiNode reads it.
#[derive(Clone, Debug, Hash, PartialEq, Serialize, Deserialize)]
pub struct InheritedInputDeclaration {
    pub role: InheritedRole,
}

/// A value local to a graph, as its Value UiNode declares it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ValueDeclaration {
    pub label: String,
    pub slot_type: SlotType,
    /// How its value is edited, as an Input's default is: what converting
    /// one into the other keeps.
    pub editing_spec: EditingSpec,
}

/// The colour kind of what a graph's image Output gives
/// (`OutputDeclaration::interface_slot`).
pub enum ShownKind<'a> {
    /// Whatever its graph is placed with.
    Fixed(TypeKind),
    /// The kind the generic image input is bound to: that of what is wired
    /// into it on the UiNode placing the graph.
    Of(&'a InputSlotContract),
}

/// An output of a graph, as its Output UiNode declares it.
#[derive(Clone, Debug, Hash, PartialEq, Serialize, Deserialize)]
pub struct OutputDeclaration {
    /// As [`InputDeclaration::id`].
    pub id: SlotId,
    pub label: String,
    pub slot_type: SlotType,
    /// As [`InputDeclaration::archetype_part`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archetype_part: Option<ArchetypePart>,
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

    /// The project's entries it places: the scenes it runs, or its rule.
    pub fn entries(&self) -> Vec<SceneId> {
        match self {
            UiNodeKind::Rule(rule) => vec![rule.entry.entry()],
            UiNodeKind::Scene(_)
            | UiNodeKind::Input(_)
            | UiNodeKind::InheritedInput(_)
            | UiNodeKind::Output(_)
            | UiNodeKind::Value(_)
            | UiNodeKind::Population(_)
            | UiNodeKind::TableSpawner(_) => self.scenes(),
        }
    }

    /// Whether a scene of `kind` may hold it: a rule, a population and a
    /// Table spawner only a particle scene, an Output only a graph scene,
    /// whose outputs are its Output UiNodes.
    pub fn may_be_placed_in(&self, kind: AuthoredSceneKind) -> bool {
        match self {
            UiNodeKind::Scene(_) => EntryKind::Scene.may_be_placed_in(kind),
            UiNodeKind::Rule(_) => EntryKind::Rule.may_be_placed_in(kind),
            UiNodeKind::Population(_) | UiNodeKind::TableSpawner(_) => {
                kind == AuthoredSceneKind::Particles
            }
            UiNodeKind::Output(_) => kind == AuthoredSceneKind::Graph,
            UiNodeKind::Input(_) | UiNodeKind::InheritedInput(_) | UiNodeKind::Value(_) => true,
        }
    }

    /// The rule it places; `None` for the other kinds.
    pub fn rule(&self) -> Option<RuleId> {
        let UiNodeKind::Rule(rule) = self else {
            return None;
        };
        Some(rule.entry)
    }

    /// The id of the input or output of its graph it declares; `None` for
    /// a UiNode placing a scene or a rule, reading an inherited input,
    /// holding a value, a population or a Table spawner.
    pub fn slot_id(&self) -> Option<&SlotId> {
        match self {
            UiNodeKind::Scene(_)
            | UiNodeKind::InheritedInput(_)
            | UiNodeKind::Value(_)
            | UiNodeKind::Rule(_)
            | UiNodeKind::Population(_)
            | UiNodeKind::TableSpawner(_) => None,
            UiNodeKind::Input(input) => Some(&input.id),
            UiNodeKind::Output(output) => Some(&output.id),
        }
    }

    /// The same UiNode, the id it declares minted again from its label when
    /// `taken` holds it: what pasting it beside itself does.
    pub fn with_slot_id_not_in(mut self, taken: &[SlotId]) -> Self {
        let (id, label) = match &mut self {
            UiNodeKind::Scene(_)
            | UiNodeKind::InheritedInput(_)
            | UiNodeKind::Value(_)
            | UiNodeKind::Rule(_)
            | UiNodeKind::Population(_)
            | UiNodeKind::TableSpawner(_) => {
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

    /// The same UiNode, placing the entries `rename` maps its own to: what
    /// moving it to another project does, where the entries have other ids.
    pub fn with_scenes_renamed(mut self, rename: impl Fn(SceneId) -> SceneId) -> Self {
        match &mut self {
            UiNodeKind::Scene(call) => {
                call.scene = rename(call.scene);
                for picked in call.picks.values_mut() {
                    *picked = rename(*picked);
                }
            }
            UiNodeKind::Rule(rule) => rule.entry = RuleId::of_entry(rename(rule.entry.entry())),
            UiNodeKind::Input(_)
            | UiNodeKind::InheritedInput(_)
            | UiNodeKind::Output(_)
            | UiNodeKind::Value(_)
            | UiNodeKind::Population(_)
            | UiNodeKind::TableSpawner(_) => {}
        }
        self
    }

    /// The slots of a UiNode of the graph's own, as the interface of a scene
    /// it would place: an Output's one input pin, the one output pin of the
    /// others, each [`GRAPH_UI_NODE_PIN`], and the input no wire feeds of a
    /// Value and of an Input of a value ([`VALUE_INPUT`]), and the one input
    /// pin of a population and of a Table spawner. `None` for a UiNode placing a scene or a
    /// rule, whose slots are that scene's or that rule's.
    pub fn own_interface(&self) -> Option<Result<Interface>> {
        let giving = |value: Option<InputSlot>, output: Result<OutputSlot>| {
            output.map(|output| Interface {
                inputs: value.into_iter().collect(),
                outputs: vec![output],
                functions: Vec::new(),
            })
        };
        let holding = |label: &str, slot_type: &SlotType, editing_spec: &EditingSpec| {
            own_value_slot(label, slot_type, editing_spec).transpose()
        };
        match self {
            UiNodeKind::Scene(_) | UiNodeKind::Rule(_) => None,
            UiNodeKind::Population(_) | UiNodeKind::TableSpawner(_) => {
                Some(table_pin().map(|input| Interface {
                    inputs: vec![input],
                    outputs: Vec::new(),
                    functions: Vec::new(),
                }))
            }
            UiNodeKind::Input(input) => Some(
                holding("Default", &input.slot_type, &input.editing_spec)
                    .and_then(|value| giving(value, input.ui_node_pin())),
            ),
            UiNodeKind::InheritedInput(input) => Some(giving(None, Ok(input.ui_node_pin()))),
            UiNodeKind::Value(value) => Some(
                holding("Value", &value.slot_type, &value.editing_spec)
                    .and_then(|held| giving(held, value.ui_node_pin())),
            ),
            UiNodeKind::Output(output) => Some(output.ui_node_pin().map(|input| Interface {
                inputs: vec![input],
                outputs: Vec::new(),
                functions: Vec::new(),
            })),
        }
    }

    /// How the value set on its input [`VALUE_INPUT`] is edited: a
    /// Value's, or an Input's. `None` for the other kinds, and for an Input
    /// of an image, which no value sets.
    pub fn editing_spec(&self) -> Option<&EditingSpec> {
        match self {
            UiNodeKind::Value(value) => Some(&value.editing_spec),
            UiNodeKind::Input(input) if input.takes_a_value() => Some(&input.editing_spec),
            UiNodeKind::Input(_)
            | UiNodeKind::Scene(_)
            | UiNodeKind::InheritedInput(_)
            | UiNodeKind::Output(_)
            | UiNodeKind::Rule(_)
            | UiNodeKind::Population(_)
            | UiNodeKind::TableSpawner(_) => None,
        }
    }

    /// A Value UiNode as the Input of its graph whose default is its value,
    /// minted an id none of `taken` is; `None` for the other kinds. Its one
    /// pin keeps its id ([`GRAPH_UI_NODE_PIN`]), so its wires hold, and its
    /// input [`VALUE_INPUT`] too, so the value set on it does.
    pub fn to_input(&self, taken: &[SlotId]) -> Option<UiNodeKind> {
        let UiNodeKind::Value(value) = self else {
            return None;
        };
        Some(UiNodeKind::Input(InputDeclaration {
            id: SlotId::normalized_not_in(&value.label, taken),
            label: value.label.clone(),
            slot_type: value.slot_type.clone(),
            editing_spec: value.editing_spec.clone(),
            archetype_part: None,
        }))
    }

    /// An Input UiNode as the Value of its default; `None` for the other
    /// kinds, for an Input with no default (an image), and for a locked one,
    /// which plays its graph's part. Its one pin keeps its id, so its wires
    /// hold, and so does its default.
    pub fn to_local_value(&self) -> Option<UiNodeKind> {
        let UiNodeKind::Input(input) = self else {
            return None;
        };
        (input.takes_a_value() && input.archetype_part.is_none()).then(|| {
            UiNodeKind::Value(ValueDeclaration {
                label: input.label.clone(),
                slot_type: input.slot_type.clone(),
                editing_spec: input.editing_spec.clone(),
            })
        })
    }

    /// Whether it plays a part of its graph's archetype: an Input or an
    /// Output its template made, which stays for the scene's whole life, or
    /// the scene would become something else.
    pub fn is_locked(&self) -> bool {
        self.archetype_part().is_some()
    }

    /// The part of its graph's archetype it plays; `None` for an unlocked
    /// UiNode.
    pub fn archetype_part(&self) -> Option<ArchetypePart> {
        match self {
            UiNodeKind::Input(input) => input.archetype_part,
            UiNodeKind::Output(output) => output.archetype_part,
            UiNodeKind::Scene(_)
            | UiNodeKind::InheritedInput(_)
            | UiNodeKind::Value(_)
            | UiNodeKind::Rule(_)
            | UiNodeKind::Population(_)
            | UiNodeKind::TableSpawner(_) => None,
        }
    }

    /// The same UiNode playing no part: what a copy of a locked one is,
    /// pasted or duplicated, so a scene never gains a second.
    pub fn without_archetype_part(mut self) -> Self {
        match &mut self {
            UiNodeKind::Input(input) => input.archetype_part = None,
            UiNodeKind::Output(output) => output.archetype_part = None,
            UiNodeKind::Scene(_)
            | UiNodeKind::InheritedInput(_)
            | UiNodeKind::Value(_)
            | UiNodeKind::Rule(_)
            | UiNodeKind::Population(_)
            | UiNodeKind::TableSpawner(_) => {}
        }
        self
    }
}

impl UiNodeKind {
    /// What of it its graph compiles to, for one session: a change
    /// recompiles the graph. All of it but what
    /// [`Self::interface_only_hash`] covers.
    pub fn compile_hash(&self) -> u64 {
        split_hashes(|compiled, interface_only| self.hash_split(None, compiled, interface_only)).0
    }

    /// What of it only its graph's interface and its own Inspector read, for
    /// one session, `own_value` being the value set on its [`VALUE_INPUT`]:
    /// a change derives the graph's interface again and compiles nothing.
    pub fn interface_only_hash(&self, own_value: Option<&Value>) -> u64 {
        split_hashes(|compiled, interface_only| {
            self.hash_split(own_value, compiled, interface_only);
        })
        .1
    }

    /// Feeds `compiled` what of it its graph compiles to, and
    /// `interface_only` what only its graph's interface reads: its editing
    /// spec, and an Input's default (`own_value`). The one place each field
    /// is sorted into either: a new field of a declaration hashed whole
    /// recompiles.
    pub(crate) fn hash_split(
        &self,
        own_value: Option<&Value>,
        compiled: &mut impl Hasher,
        interface_only: &mut impl Hasher,
    ) {
        std::mem::discriminant(self).hash(compiled);
        match self {
            UiNodeKind::Scene(call) => call.hash(compiled),
            UiNodeKind::Rule(rule) => rule.hash(compiled),
            UiNodeKind::Population(population) => population.hash(compiled),
            UiNodeKind::TableSpawner(spawner) => spawner.hash(compiled),
            UiNodeKind::InheritedInput(input) => input.hash(compiled),
            UiNodeKind::Output(output) => output.hash(compiled),
            UiNodeKind::Input(InputDeclaration {
                id,
                label,
                slot_type,
                editing_spec,
                archetype_part,
            }) => {
                (id, label, slot_type, archetype_part).hash(compiled);
                (editing_spec, own_value).hash(interface_only);
            }
            // Its value is in neither: the compiled graph reads it from the
            // value store, live.
            UiNodeKind::Value(ValueDeclaration {
                label,
                slot_type,
                editing_spec,
            }) => {
                (label, slot_type).hash(compiled);
                editing_spec.hash(interface_only);
            }
        }
    }
}

/// The two hashes `write` feeds: what compiles, and what only the interface
/// reads.
pub(crate) fn split_hashes(
    write: impl FnOnce(&mut DefaultHasher, &mut DefaultHasher),
) -> (u64, u64) {
    let mut compiled = DefaultHasher::new();
    let mut interface_only = DefaultHasher::new();
    write(&mut compiled, &mut interface_only);
    (compiled.finish(), interface_only.finish())
}

/// The one input pin of a population and of a Table spawner: any Table, each
/// of whose rows is a particle.
fn table_pin() -> Result<InputSlot> {
    let mut pin = InputSlot::new(
        InputSlotContract::bundle(
            graph_ui_node_pin_id(),
            BundleContract::new(Vec::new(), true)?,
        )
        .generic(),
    );
    pin.label = Some("Table".to_owned());
    Ok(pin)
}

impl InheritedInputDeclaration {
    fn ui_node_pin(&self) -> OutputSlot {
        let mut pin = OutputSlot::new(OutputSlotContract::new(
            graph_ui_node_pin_id(),
            self.role.simple_type(),
            Produces::Fixed(self.role.driver_encoding()),
        ));
        pin.label = Some(self.role.label().to_owned());
        pin
    }
}

impl ValueDeclaration {
    fn ui_node_pin(&self) -> Result<OutputSlot> {
        output_slot(graph_ui_node_pin_id(), &self.label, &self.slot_type)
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
    /// The input it declares in its graph's interface, at `default`, the
    /// default set on it, or its type's where it holds none of its type:
    /// what an input of the UiNodes placing the graph is reset to, which
    /// placing the graph copies.
    pub fn interface_slot(&self, default: Option<&Value>) -> Result<InputSlot> {
        let mut slot = input_slot(self.id.clone(), &self.label, &self.slot_type)?;
        if let Some(part) = self.archetype_part {
            slot.contract.role = Some(Role::Archetype(part));
        }
        let data_type = DataType::Slot(self.slot_type.clone());
        slot.default = match default {
            Some(default) if data_type.holds(default) => Some(default.clone()),
            Some(_) | None => data_type.default_value(),
        };
        slot.editing_spec = self.editing_spec.clone();
        Ok(slot)
    }

    /// Whether a value sets its default: not an image's, which only a wire
    /// gives.
    pub fn takes_a_value(&self) -> bool {
        DataType::Slot(self.slot_type.clone())
            .default_value()
            .is_some()
    }

    fn ui_node_pin(&self) -> Result<OutputSlot> {
        output_slot(graph_ui_node_pin_id(), &self.label, &self.slot_type)
    }
}

impl OutputDeclaration {
    /// The output it declares in its graph's interface, an image of the
    /// colour kind `shown` says, its kind declared otherwise.
    pub fn interface_slot(&self, shown: Option<ShownKind>) -> Result<OutputSlot> {
        let mut slot = self.unplayed_interface_slot(shown)?;
        if let Some(part) = self.archetype_part {
            slot.contract.role = Some(Role::Archetype(part));
        }
        Ok(slot)
    }

    /// [`Self::interface_slot`], before it plays its archetype part.
    fn unplayed_interface_slot(&self, shown: Option<ShownKind>) -> Result<OutputSlot> {
        let Some(shown) = shown else {
            return output_slot(self.id.clone(), &self.label, &self.slot_type);
        };
        let simple = simple_type(&self.slot_type)?;
        let mut slot = match shown {
            ShownKind::Fixed(kind) => {
                let slot_type = SimpleType::new(kind, simple.shape(), simple.wrappers())?;
                return output_slot(self.id.clone(), &self.label, &SlotType::Simple(slot_type));
            }
            ShownKind::Of(input) => OutputSlot::new(OutputSlotContract::kind_of(
                self.id.clone(),
                input,
                simple.clone(),
            )),
        };
        slot.label = Some(self.label.to_owned());
        Ok(slot)
    }

    /// The colour kind it shows with `wired` wired into it, as its pin binds
    /// it (`Interface::bind`): `None` for an output of no image of any
    /// colour, or one wired what it does not take.
    pub fn shown_kind(&self, wired: Option<SlotType>) -> Option<TypeKind> {
        let pin = self.ui_node_pin().ok()?;
        if !pin.contract.generic {
            return None;
        }
        let interface = Interface {
            inputs: vec![pin],
            outputs: Vec::new(),
            functions: Vec::new(),
        };
        let bound_types = interface.bind(|_| wired.clone()).ok()?;
        let bound = bound_types.type_of(&graph_ui_node_pin_id())?;
        bound.as_simple().map(|simple| *simple.kind())
    }

    fn ui_node_pin(&self) -> Result<InputSlot> {
        input_slot(graph_ui_node_pin_id(), &self.label, &self.slot_type)
    }
}

/// The entry of the value store the authored scene `scene` reads the value of
/// its Value UiNode `node` through, or the default of its Input UiNode
/// `node` while shown on its own: its input [`VALUE_INPUT`], an unwired
/// input like any other.
pub fn own_ui_node_value_key(scene: SceneId, node: NodeId) -> ValueKey {
    ValueKey::UnwiredNodeInput {
        scene,
        node,
        slot: SlotPath::of_slot(value_input_id()),
    }
}

/// The input of a Value or an Input UiNode no wire feeds, labelled `label`,
/// at its type's default until a value is set on it; `None` for a type no
/// value sets (an image).
fn own_value_slot(
    label: &str,
    slot_type: &SlotType,
    editing_spec: &EditingSpec,
) -> Option<Result<InputSlot>> {
    let default = DataType::Slot(slot_type.clone()).default_value()?;
    Some(
        input_slot(value_input_id(), label, slot_type).map(|mut slot| {
            slot.contract = slot.contract.value_only();
            slot.with_default(default, editing_spec.clone())
        }),
    )
}

/// An input `id` of type `slot_type`, labelled `label`: an input of a
/// graph's interface, or the pin of its Output UiNode. An image of
/// `Radiance` is any colour, bound to the kind of what is wired into it
/// (`Interface::bind`): a graph showing a PNG gives a `Color`.
fn input_slot(id: SlotId, label: &str, slot_type: &SlotType) -> Result<InputSlot> {
    let simple = simple_type(slot_type)?;
    let contract = match is_image_of_any_colour(simple) {
        true => InputSlotContract::new(id, simple.clone(), any_colour_accepts(simple)).generic(),
        false => InputSlotContract::new(id, simple.clone(), accepts(simple)?),
    };
    let mut slot = InputSlot::new(contract);
    slot.label = Some(label.to_owned());
    Ok(slot)
}

/// Whether a graph's input or output of type `simple` is an image of any
/// colour: declared of `Radiance`, the widest colour kind.
fn is_image_of_any_colour(simple: &SimpleType) -> bool {
    simple.shape() == Shape::Image && *simple.kind() == TypeKind::Radiance
}

/// What a graph's image input of any colour, of type `simple`, accepts: the
/// float encoding in linear light of the kind it is bound to
/// (`image_working_encoding`).
fn any_colour_accepts(simple: &SimpleType) -> Accepts {
    let alpha = working_alpha(simple);
    Accepts::Color(ColorAccepts {
        color: Some(ColorParts {
            spaces: Part::List(vec![ColorSpace::LinearSrgb]),
            alphas: Part::List(vec![alpha]),
            widths: Part::List(vec![NormalizedWidth::F16]),
            range: AcceptedRange::Overshoot,
        }),
        radiance: Some(RadianceParts {
            alphas: Part::List(vec![alpha]),
            widths: Part::List(vec![FloatWidth::F16]),
        }),
        alpha_removal: AlphaRemoval::default(),
        radiance_to_color: RadianceToColor::default(),
    })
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
/// type and Image ("Number Output"); a particle scene's population
/// ("Particles from Table"). Each Input, Output and Value labelled by its
/// type, its default the type's. Built once.
pub fn own_ui_node_entries() -> &'static [OwnUiNodeEntry] {
    static ENTRIES: LazyLock<Vec<OwnUiNodeEntry>> = LazyLock::new(build_own_ui_node_entries);
    &ENTRIES
}

fn build_own_ui_node_entries() -> Vec<OwnUiNodeEntry> {
    let values = value_types();
    let mut entries: Vec<OwnUiNodeEntry> = values
        .iter()
        .map(|(kind, slot_type)| OwnUiNodeEntry {
            id: format!("value.{}", kind.id()),
            name: kind.label().to_owned(),
            kind: UiNodeKind::Value(ValueDeclaration {
                label: kind.label().to_owned(),
                slot_type: slot_type.clone(),
                editing_spec: EditingSpec::default(),
            }),
        })
        .collect();
    let value_inputs = values
        .iter()
        // "Date Input" is the inherited one: the date the scene is shown at.
        .filter(|(kind, _)| *kind != TypeKind::Date)
        .map(|(kind, slot_type)| (Some(*kind), slot_type.clone()))
        .chain(std::iter::once((None, SlotType::RADIANCE_IMAGE)));
    for (kind, slot_type) in value_inputs {
        let (id, label) = type_id_and_label(kind);
        entries.push(OwnUiNodeEntry {
            id: format!("input.{id}"),
            name: format!("{label} Input"),
            kind: UiNodeKind::Input(InputDeclaration {
                id: SlotId::normalized_from(label),
                label: label.to_owned(),
                slot_type,
                editing_spec: EditingSpec::default(),
                archetype_part: None,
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
        .map(|(kind, slot_type)| (Some(*kind), slot_type.clone()))
        .chain(std::iter::once((None, SlotType::RADIANCE_IMAGE)));
    for (kind, slot_type) in outputs {
        let (id, label) = type_id_and_label(kind);
        entries.push(OwnUiNodeEntry {
            id: format!("output.{id}"),
            name: format!("{label} Output"),
            kind: UiNodeKind::Output(OutputDeclaration {
                id: SlotId::normalized_from(label),
                label: label.to_owned(),
                slot_type,
                archetype_part: None,
            }),
        });
    }
    entries.push(OwnUiNodeEntry {
        id: "particles.from_table".to_owned(),
        name: "Particles from Table".to_owned(),
        kind: UiNodeKind::Population(PopulationDeclaration {}),
    });
    entries.push(OwnUiNodeEntry {
        id: "particles.spawn_from_table".to_owned(),
        name: "Spawn from Table".to_owned(),
        kind: UiNodeKind::TableSpawner(TableSpawnerDeclaration {}),
    });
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
/// `SimpleType::value_encoding` and a default value. A colour is offered
/// with its alpha.
fn value_types() -> Vec<(TypeKind, SlotType)> {
    TypeKind::iter()
        .filter_map(|kind| {
            let simple = SimpleType::single(kind);
            [simple.clone(), simple.with_alpha()]
                .into_iter()
                .find_map(|simple| {
                    simple.value_encoding().ok()?;
                    let slot_type = SlotType::Simple(simple);
                    DataType::Slot(slot_type.clone()).default_value()?;
                    Some((kind, slot_type))
                })
        })
        .collect()
}

#[expect(clippy::unwrap_used, reason = "a constant following the id convention")]
pub(crate) fn graph_ui_node_pin_id() -> SlotId {
    SlotId::new(GRAPH_UI_NODE_PIN).unwrap()
}

#[expect(clippy::unwrap_used, reason = "a constant following the id convention")]
pub fn value_input_id() -> SlotId {
    SlotId::new(VALUE_INPUT).unwrap()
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
    let alpha = working_alpha(simple);
    match simple.kind() {
        TypeKind::Color => Encoding::color(
            ColorSpace::LinearSrgb,
            alpha,
            ColorStorage::float(FloatWidth::F16, ColorRange::Overshoot),
        ),
        TypeKind::Radiance => Ok(Encoding::radiance(
            FloatWidth::F16,
            RadianceUnit::Relative,
            alpha,
        )),
        TypeKind::Normalized => Ok(Encoding::Normalized(NormalizedWidth::F16)),
        TypeKind::Number => Ok(Encoding::Number(FloatWidth::F16)),
        kind => Err(unsupported_error!(
            "an image of {kind:?} in a float encoding"
        )),
    }
}

/// The alpha an image of `simple` is held with in a float encoding:
/// premultiplied, or none.
fn working_alpha(simple: &SimpleType) -> AlphaEncoding {
    match simple.wrappers().with_alpha {
        true => AlphaEncoding::Premultiplied,
        false => AlphaEncoding::Opaque,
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

    /// A graph made from a template is of the template's archetype, from
    /// the parts its locked UiNodes play.
    #[test]
    fn a_template_makes_a_graph_of_its_archetype() {
        use crate::ui_graph::{UiGraph, UiNode};
        use compiler::ir::UpdateRate;
        use slots::Archetype;
        for (template, archetype) in [
            (GraphTemplate::ImageGenerator, Archetype::Generator),
            (GraphTemplate::ImageModifier, Archetype::Modifier),
            (GraphTemplate::ImageTransition, Archetype::Transition),
            (GraphTemplate::ImageBlend, Archetype::Blend),
        ] {
            let ui_graph = UiGraph {
                scene: SceneId::from_raw(1),
                nodes: (template.ui_nodes().into_iter().zip(1..))
                    .map(|(kind, counter)| {
                        assert!(kind.is_locked());
                        UiNode {
                            instance_label: format!("node {counter}"),
                            id: NodeId::new(0, counter),
                            kind,
                            update_rate: UpdateRate::EveryFrame,
                            split_inputs: Default::default(),
                            input_default: None,
                            enabled: true,
                            compile_time_values: Default::default(),
                        }
                    })
                    .collect(),
                connections: Vec::new(),
            };
            let interface =
                crate::graph_interface(&ui_graph, &scene_format::CallableScenes::new()).unwrap();
            assert_eq!(
                interface.signature().archetype(),
                Some(archetype),
                "{}",
                template.label()
            );
        }
    }

    /// A locked Input plays its graph's part: it stays an Input, and a copy
    /// of it plays none.
    #[test]
    fn a_locked_input_converts_to_no_value_and_its_copy_is_unlocked() {
        let ui_nodes = GraphTemplate::ImageTransition.ui_nodes();
        let progress = (ui_nodes.iter())
            .find(|kind| kind.archetype_part() == Some(ArchetypePart::TransitionProgress))
            .unwrap();
        assert!(progress.to_local_value().is_none());
        let copy = progress.clone().without_archetype_part();
        assert!(!copy.is_locked());
        assert!(copy.to_local_value().is_some());
    }

    /// A Value and an Input of a value hold it on an input of their own,
    /// under one id, which no wire feeds; an Input of an image holds none.
    #[test]
    fn a_value_and_an_input_s_default_are_an_input_no_wire_feeds() {
        let held = |id: &str| {
            let interface = own_ui_node(id)
                .unwrap()
                .kind
                .own_interface()
                .unwrap()
                .unwrap();
            interface
                .input(VALUE_INPUT)
                .map(|slot| (slot.contract.feeding.takes_a_wire(), slot.default.is_some()))
        };
        assert_eq!(held("value.number"), Some((false, true)));
        assert_eq!(held("input.number"), Some((false, true)));
        assert_eq!(held("input.image"), None);
        let image = &own_ui_node("input.image").unwrap().kind;
        assert!(image.to_local_value().is_none());
    }
}
