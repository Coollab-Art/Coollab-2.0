//! What a UiNode of the graph format is: the call of a scene, one of its
//! graph's own inputs or outputs, which make the graph's interface
//! (`graph_scene`), a value local to its graph, a Math Expression, Audio Levels - and in a
//! particle scene (`particle_scene`), a particle rule, or a Table of its particles: their
//! population, or a spawner of a particle per row.
//! What the document stores of it, and what the lowering matches on.

use crate::default_function::slot_stand_in_function;
use crate::{AudioBands, ExpressionDeclaration};
use crate::{HeldRule, RuleId};
use compiler::ir::ValueFunctionType;
use compiler::particles::Dimension;
use runtime::operations::prelude::DataType;
use runtime::{NodeId, ValueKey};
use scene_format::{EntryMetadata, InterfaceState, SceneId};
use serde::{Deserialize, Serialize};
use slots::prelude::Value;
use slots::{
    AcceptedEncodings, AlphaEncoding, ArchetypePart, Arriving, BundleContract, ClockRole,
    ColorAccepts, DefaultFunction, EditingSpec, Encoding, Form, Generic, Held, InheritedRole,
    InputSlot, InputSlotContract, Interface, LeafType, OutputSlot, OutputSlotContract,
    ProducedEncoding, RadianceParts, Role, SlotId, SlotPath, SlotType, ValueType,
};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, LazyLock};
use strum::IntoEnumIterator;
use utils::{Error, OptionExt, Result, internal_error, unsupported_error, user_error};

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
    Scene(PlacedScene),
    /// One of its graph's inputs: what a graph placing it wires into the
    /// input, or sets on it. Its one output pin ([`GRAPH_UI_NODE_PIN`]) gives it
    /// to the UiNodes inside; shown on its own, its graph gives the default
    /// set on its input [`VALUE_INPUT`], which placing the graph copies
    /// onto the UiNode placing it - or, an Input of an image, the function standing in for its
    /// graph's input, a UiNode it owns for its input [`DEFAULT_FUNCTION_INPUT`].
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
    /// A Table wired into its one input pin ([`GRAPH_UI_NODE_PIN`]) whose
    /// rows are a particle scene's particles, each column playing a role
    /// giving them their starting value of that attribute: a fixed
    /// population, or a spawner at each frame ([`TableUse`]). Only in a
    /// particle scene.
    // TODO(Particles) fireworks in the editor: another particle scene's deaths Table wired into a
    // spawner, once a scene takes a Table input - no Input UiNode holds a Table yet.
    TableOfParticles(TableOfParticlesDeclaration),
    /// A Math Expression: the WGSL expression typed on it, a Number input per name it reads
    /// ([`ExpressionDeclaration`]). Placed as the Brick it makes, which no project holds: its own
    /// interface is that scene's, and it places a scene ([`Self::places_a_scene`]) though it
    /// names none of the project ([`Self::scene`]).
    Expression(ExpressionDeclaration),
    /// Audio Levels: how loud each of its bands of frequencies is, a Number output per band
    /// ([`AudioBands`]). Placed, as a Math Expression is, as the scene it makes.
    AudioLevels(AudioBands),
}

/// What the pins of a UiNode come from ([`UiNodeKind::pins_from`]).
pub enum PinsFrom<'a> {
    Scene(&'a PlacedScene),
    Rule(&'a RuleCall),
    /// Its own, one pin each, or why it can have none (a Bundle's).
    Own(Result<Interface>),
}

/// The id of the one pin of every UiNode intrinsic to a scene: an Output's
/// input pin, the output pin of the others. The same for every kind, so a
/// kind replaced by another keeps its wires.
pub const GRAPH_UI_NODE_PIN: &str = "value";

/// The id of the input of a Value UiNode, its value, and of an Input UiNode
/// of a value, its default: no wire feeds it (`Feeding::ValueOnly`), the
/// Inspector sets it. The same for both, so converting one into the other
/// keeps it.
pub const VALUE_INPUT: &str = "own_value";

/// The id of the input of an Input UiNode of an image: the function it gives while its graph is
/// shown on its own, a UiNode it owns, placed as its graph's input places one while nothing is
/// wired into it. Only that UiNode feeds it (`Feeding::Owned`). See `309-Default Functions.md`.
pub const DEFAULT_FUNCTION_INPUT: &str = "default_function";

#[derive(Clone, Debug, Hash, PartialEq, Serialize, Deserialize)]
pub struct PlacedScene {
    pub scene: SceneId,
    pub placed_as: PlacedAs,
}

/// What a UiNode placing a scene makes of it, which the user picks by the
/// nodes menu's tab they place it from, and switches in the Inspector: a
/// particle scene runs as a scene of its own anywhere, or joins a particle
/// scene's system as a pack.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlacedAs {
    /// Run as a scene, its outputs its own: a particle scene steps a system
    /// of its own, its image an Image Generator's.
    Scene,
    /// A particle scene inlined into the system of the particle scene
    /// holding it, which only one of the same dimension may (`Pack`).
    Pack,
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

/// A Brick playing simulation roles placed in a particle scene as a rule, by
/// the project's entry holding it.
#[derive(Clone, Debug, Hash, PartialEq, Serialize, Deserialize)]
pub struct RuleCall {
    pub entry: RuleId,
}

/// What placing an entry of a project or a library needs to know of it, as its holder derived it:
/// a scene, run by a [`PlacedScene`], or a Brick playing simulation roles - a rule, which a
/// particle scene places by a [`RuleCall`], and a node graph as a scene when it wires one of its
/// outputs.
#[derive(Clone, Copy, Debug)]
pub struct EntryToPlace<'a> {
    /// Its interface as a scene.
    pub interface: InterfaceState<&'a Arc<Interface>, &'a Error>,
    /// The rule it is, or why what it declares does not load; `None` for a scene.
    pub rule: Option<std::result::Result<&'a HeldRule, &'a Error>>,
}

/// Where an entry is placed: the authored scene's kind, and a particle scene's dimension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlacementTarget {
    pub kind: AuthoredSceneKind,
    /// `None` for a node graph.
    pub dimension: Option<Dimension>,
}

impl EntryToPlace<'_> {
    pub fn is_rule(&self) -> bool {
        self.rule.is_some()
    }

    /// Whether a node graph may place it as a scene: a scene, or a rule one of whose outputs it
    /// wires - an output of its interface. A rule whose interface is not ready is, for its UiNode
    /// to say why.
    pub fn can_be_placed_as_scene(&self) -> bool {
        !self.is_rule()
            || (self.interface.ready()).is_none_or(|interface| !interface.outputs.is_empty())
    }

    /// The UiNode placing the project's entry `entry` in a scene of `scene_kind`
    /// ([`Self::is_placed_as_rule_in`]).
    pub fn ui_node_placing(
        &self,
        entry: SceneId,
        scene_kind: AuthoredSceneKind,
    ) -> Result<UiNodeKind> {
        Ok(if self.is_placed_as_rule_in(scene_kind)? {
            UiNodeKind::Rule(RuleCall {
                entry: RuleId::of_entry(entry),
            })
        } else {
            UiNodeKind::Scene(PlacedScene::new(entry))
        })
    }

    /// Whether a scene of `scene_kind` places it as a rule - a particle scene a rule - else as a
    /// scene: a user error for a rule a node graph cannot place.
    pub fn is_placed_as_rule_in(&self, scene_kind: AuthoredSceneKind) -> Result<bool> {
        match scene_kind {
            AuthoredSceneKind::Particles => Ok(self.is_rule()),
            AuthoredSceneKind::Graph if self.can_be_placed_as_scene() => Ok(false),
            AuthoredSceneKind::Graph => Err(rule_wired_by_no_graph_error()),
        }
    }

    /// The dimension a UiNode placing it at `target` binds its pins following the dimension to:
    /// a particle scene's, for a rule ([`Self::is_placed_as_rule_in`]); `None` for a scene, bound
    /// to what is wired into it.
    pub fn placed_in_dimension(&self, target: PlacementTarget) -> Result<Option<Dimension>> {
        Ok(if self.is_placed_as_rule_in(target.kind)? {
            target.dimension
        } else {
            None
        })
    }

    /// The pins of a UiNode placing it at `target` ([`Self::is_placed_as_rule_in`]): its rule's,
    /// following the dimension, which its placement binds to the particle scene's, failing where
    /// its rule does not compile in that dimension; else its interface as a scene. Errs as
    /// `is_placed_as_rule_in` does.
    pub fn interface_in(&self, target: PlacementTarget) -> Result<InterfaceState> {
        if !self.is_placed_as_rule_in(target.kind)? {
            return Ok(self.interface.cloned());
        }
        let dimension =
            (target.dimension).internal_context("a rule placed in a scene of no dimension")?;
        Ok(match self.rule {
            Some(Ok(rule)) => rule.interface_in(dimension),
            Some(Err(error)) => InterfaceState::Failed(error.clone()),
            None => return Err(internal_error!("a rule placed of no rule")),
        })
    }
}

/// The user error of placing a rule as a scene, none of whose outputs a graph wires.
pub fn rule_wired_by_no_graph_error() -> Error {
    user_error!("a node graph wires none of this particle rule's outputs")
        .fix("place it in a particle scene")
}

/// A Table of a particle scene's particles: nothing authored on it but
/// what it is used as, and its wire.
#[derive(Clone, Debug, Hash, PartialEq, Serialize, Deserialize)]
pub struct TableOfParticlesDeclaration {
    pub table_use: TableUse,
}

/// What a particle scene makes of the rows of a Table of its particles.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, Serialize, Deserialize, strum::EnumIter)]
#[serde(rename_all = "snake_case")]
pub enum TableUse {
    /// Its rows are the particles, a fixed population.
    Population,
    /// A particle is born of each of its rows at each frame.
    Spawner,
}

impl TableUse {
    /// What the user knows a UiNode of it as.
    pub fn name(self) -> &'static str {
        match self {
            TableUse::Population => "Particles from Table",
            TableUse::Spawner => "Spawn from Table",
        }
    }

    /// The UiNode intrinsic to a scene using a Table as this.
    pub fn kind(self) -> UiNodeKind {
        UiNodeKind::TableOfParticles(TableOfParticlesDeclaration { table_use: self })
    }
}

/// An input of a graph, as its Input UiNode declares it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InputDeclaration {
    /// What the wires and values of the graphs placing it name it by:
    /// minted from the label when it is made (`SlotId::normalized_not_in`
    /// the graph's other inputs' and outputs'), and kept when the label
    /// changes.
    pub id: SlotId,
    pub label: String,
    pub slot_type: SlotType,
    /// How the values of the input it declares are edited, by the graphs
    /// placing it and by its own default's widget.
    pub editing_spec: EditingSpec,
    /// The part of its graph's archetype it plays, set by the template the
    /// graph was made from: it locks the UiNode ([`UiNodeKind::is_locked`]).
    /// A copy of it plays none ([`UiNodeKind::clear_archetype_part`]).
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

/// The colour ValueType of what a graph's image Output gives
/// (`OutputDeclaration::interface_slot`).
pub enum ShownValueType<'a> {
    /// Whatever its graph is placed with.
    Fixed(ValueType),
    /// The ValueType the generic image input is bound to: that of what is wired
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
    pub archetype_part: Option<ArchetypePart>,
}

impl UiNodeKind {
    /// The project's entries it places: the scenes it runs, or its rule.
    pub fn entries(&self) -> Vec<SceneId> {
        match self {
            UiNodeKind::Rule(rule) => vec![rule.entry.entry()],
            UiNodeKind::Scene(_)
            | UiNodeKind::Input(_)
            | UiNodeKind::InheritedInput(_)
            | UiNodeKind::Output(_)
            | UiNodeKind::Value(_)
            | UiNodeKind::TableOfParticles(_)
            | UiNodeKind::Expression(_)
            | UiNodeKind::AudioLevels(_) => self.scene().into_iter().collect(),
        }
    }

    /// The particle scene `scene` packed in a particle scene (`PlacedAs::Pack`).
    pub fn pack(scene: SceneId) -> Self {
        UiNodeKind::Scene(PlacedScene::pack(scene))
    }

    /// Whether a scene of `kind` may hold it: a rule and a Table of
    /// particles only a particle scene, an Output only a graph scene, whose
    /// outputs are its Output UiNodes.
    pub fn may_be_placed_in(&self, kind: AuthoredSceneKind) -> bool {
        match self {
            UiNodeKind::Scene(_) => true,
            UiNodeKind::Rule(_) | UiNodeKind::TableOfParticles(_) => {
                kind == AuthoredSceneKind::Particles
            }
            UiNodeKind::Output(_) => kind == AuthoredSceneKind::Graph,
            UiNodeKind::Input(_)
            | UiNodeKind::InheritedInput(_)
            | UiNodeKind::Value(_)
            | UiNodeKind::Expression(_)
            | UiNodeKind::AudioLevels(_) => true,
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
    /// holding a value, a Table of particles, a Math Expression, or Audio Levels.
    pub fn slot_id(&self) -> Option<&SlotId> {
        match self {
            UiNodeKind::Scene(_)
            | UiNodeKind::InheritedInput(_)
            | UiNodeKind::Value(_)
            | UiNodeKind::Rule(_)
            | UiNodeKind::TableOfParticles(_)
            | UiNodeKind::Expression(_)
            | UiNodeKind::AudioLevels(_) => None,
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
            | UiNodeKind::TableOfParticles(_)
            | UiNodeKind::Expression(_)
            | UiNodeKind::AudioLevels(_) => {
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

    /// The entry whose inputs it takes, the scene it places or its rule's: the one whose defaults
    /// it places into its inputs left unwired, as UiNodes it owns (`ui_graph::defaults_to_place`).
    /// `None` for a UiNode intrinsic to the scene.
    pub fn scene_or_rule_entry(&self) -> Option<SceneId> {
        match self {
            UiNodeKind::Scene(call) => Some(call.scene),
            UiNodeKind::Rule(rule) => Some(rule.entry.entry()),
            UiNodeKind::Input(_)
            | UiNodeKind::InheritedInput(_)
            | UiNodeKind::Output(_)
            | UiNodeKind::Value(_)
            | UiNodeKind::TableOfParticles(_)
            | UiNodeKind::Expression(_)
            | UiNodeKind::AudioLevels(_) => None,
        }
    }

    /// The scene it places; `None` for a UiNode intrinsic to the scene.
    pub fn scene(&self) -> Option<SceneId> {
        self.as_placed_scene().map(|call| call.scene)
    }

    /// Whether a scene is placed for it: a project's, or the one a Math Expression or Audio Levels
    /// makes.
    pub fn places_a_scene(&self) -> bool {
        matches!(
            self,
            UiNodeKind::Scene(_) | UiNodeKind::Expression(_) | UiNodeKind::AudioLevels(_)
        )
    }

    /// The call it is; `None` for a UiNode intrinsic to the scene.
    pub fn as_placed_scene(&self) -> Option<&PlacedScene> {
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
            UiNodeKind::Scene(call) => call.scene = rename(call.scene),
            UiNodeKind::Rule(rule) => rule.entry = RuleId::of_entry(rename(rule.entry.entry())),
            UiNodeKind::Input(_)
            | UiNodeKind::InheritedInput(_)
            | UiNodeKind::Output(_)
            | UiNodeKind::Value(_)
            | UiNodeKind::TableOfParticles(_)
            | UiNodeKind::Expression(_)
            | UiNodeKind::AudioLevels(_) => {}
        }
        self
    }

    /// The slots of a UiNode intrinsic to the scene, as the interface of a scene
    /// it would place: an Output's one input pin, the one output pin of the
    /// others, each [`GRAPH_UI_NODE_PIN`], the input no wire feeds of a
    /// Value and of an Input of a value ([`VALUE_INPUT`]), the input of an Input of an image the
    /// UiNode it owns feeds ([`DEFAULT_FUNCTION_INPUT`]), and the one input
    /// pin of a Table of particles, and a Math Expression's, those of the Brick it makes: a
    /// Number input per name it reads - and Audio Levels', its bands'. `None` for a UiNode placing
    /// a scene or a rule of the project, whose slots are that scene's or that rule's.
    pub fn own_interface(&self) -> Option<Result<Interface>> {
        match self.pins_from() {
            PinsFrom::Own(interface) => Some(interface),
            PinsFrom::Scene(_) | PinsFrom::Rule(_) => None,
        }
    }

    /// What its pins come from: the scene or the rule it places, or its own interface
    /// ([`Self::own_interface`]).
    pub fn pins_from(&self) -> PinsFrom<'_> {
        let giving = |value: Option<InputSlot>, output: Result<OutputSlot>| {
            output.map(|output| Interface {
                inputs: value.into_iter().collect(),
                outputs: vec![output],
            })
        };
        let holding = |label: &str, slot_type: &SlotType, editing_spec: &EditingSpec| {
            own_value_slot(label, slot_type, editing_spec).transpose()
        };
        PinsFrom::Own(match self {
            UiNodeKind::Scene(call) => return PinsFrom::Scene(call),
            UiNodeKind::Rule(call) => return PinsFrom::Rule(call),
            UiNodeKind::TableOfParticles(_) => table_pin().map(|input| Interface {
                inputs: vec![input],
                outputs: Vec::new(),
            }),
            UiNodeKind::Input(input) => input.own_interface(),
            UiNodeKind::InheritedInput(input) => giving(None, Ok(input.ui_node_pin())),
            UiNodeKind::Value(value) => holding("Value", &value.slot_type, &value.editing_spec)
                .and_then(|held| giving(held, value.ui_node_pin())),
            UiNodeKind::Output(output) => output.ui_node_pin().map(|input| Interface {
                inputs: vec![input],
                outputs: Vec::new(),
            }),
            UiNodeKind::Expression(expression) => expression.interface(),
            UiNodeKind::AudioLevels(bands) => bands.interface(),
        })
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
            | UiNodeKind::TableOfParticles(_)
            | UiNodeKind::Expression(_)
            | UiNodeKind::AudioLevels(_) => None,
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
        (input.takes_a_value() && !self.is_locked()).then(|| {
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
            | UiNodeKind::TableOfParticles(_)
            | UiNodeKind::Expression(_)
            | UiNodeKind::AudioLevels(_) => None,
        }
    }

    /// Stops it playing a part, as a copy of it does, so a scene never gains
    /// a second UiNode playing one of its parts.
    pub fn clear_archetype_part(&mut self) {
        match self {
            UiNodeKind::Input(input) => input.archetype_part = None,
            UiNodeKind::Output(output) => output.archetype_part = None,
            UiNodeKind::Scene(_)
            | UiNodeKind::InheritedInput(_)
            | UiNodeKind::Value(_)
            | UiNodeKind::Rule(_)
            | UiNodeKind::TableOfParticles(_)
            | UiNodeKind::Expression(_)
            | UiNodeKind::AudioLevels(_) => {}
        }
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
            UiNodeKind::TableOfParticles(table) => table.hash(compiled),
            UiNodeKind::InheritedInput(input) => input.hash(compiled),
            UiNodeKind::Expression(expression) => expression.hash(compiled),
            // Whole: a band's name and its default center and width recompile; the values its
            // UiNode sets on their inputs are in neither.
            UiNodeKind::AudioLevels(bands) => bands.hash(compiled),
            // The part it plays is only its slot's role in the interface.
            UiNodeKind::Output(OutputDeclaration {
                id,
                label,
                slot_type,
                archetype_part,
            }) => {
                (id, label, slot_type).hash(compiled);
                archetype_part.hash(interface_only);
            }
            UiNodeKind::Input(InputDeclaration {
                id,
                label,
                slot_type,
                editing_spec,
                archetype_part,
            }) => {
                (id, label, slot_type).hash(compiled);
                (editing_spec, own_value, archetype_part).hash(interface_only);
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

/// The one input pin of a Table of particles: any Table, each of whose rows
/// is a particle.
fn table_pin() -> Result<InputSlot> {
    let pin = InputSlot::new(
        InputSlotContract::bundle(
            graph_ui_node_pin_id(),
            BundleContract::new(Vec::new(), true)?,
        )
        .generic(),
    );
    Ok(pin.with_label(Some("Table".to_owned()), None))
}

impl InheritedInputDeclaration {
    fn ui_node_pin(&self) -> OutputSlot {
        OutputSlot::new(self.role.output_contract(graph_ui_node_pin_id()))
            .with_label(Some(self.role.label().to_owned()), None)
    }
}

impl ValueDeclaration {
    fn ui_node_pin(&self) -> Result<OutputSlot> {
        output_slot(graph_ui_node_pin_id(), &self.label, &self.slot_type)
    }
}

impl PlacedScene {
    /// Running `scene`.
    pub fn new(scene: SceneId) -> Self {
        Self {
            scene,
            placed_as: PlacedAs::Scene,
        }
    }

    /// The particle scene `scene` as a pack (`UiNodeKind::pack`).
    pub fn pack(scene: SceneId) -> Self {
        Self {
            placed_as: PlacedAs::Pack,
            ..Self::new(scene)
        }
    }
}

impl InputDeclaration {
    /// Its pins: its one output pin, and the input no wire feeds of an Input of a value, its
    /// default ([`VALUE_INPUT`]), or of an image, the function it gives shown on its own
    /// ([`DEFAULT_FUNCTION_INPUT`]) - the one standing in for its graph's input, a UiNode it owns.
    pub fn own_interface(&self) -> Result<Interface> {
        let own_input = match own_value_slot("Default", &self.slot_type, &self.editing_spec) {
            Some(held) => Some(held?),
            None if self.slot_type.is_function_of_a_position_2d() => {
                Some(self.default_function_slot()?)
            }
            None => None,
        };
        Ok(Interface {
            inputs: own_input.into_iter().collect(),
            outputs: vec![self.ui_node_pin()?],
        })
    }

    /// The input [`DEFAULT_FUNCTION_INPUT`] of an Input of an image: the slot its graph's
    /// interface declares, placing the same function standing in for it, fed only by the UiNode
    /// it owns.
    fn default_function_slot(&self) -> Result<InputSlot> {
        let id = SlotId::new(DEFAULT_FUNCTION_INPUT)?;
        let mut slot = self.slot_of(id, "Default")?;
        slot.contract = slot.contract.owned();
        slot.default_function = self.stand_in_function()?;
        Ok(slot)
    }

    /// The function standing in for its graph's input while nothing is wired into it, by its role
    /// and its type, which its UiNode shown on its own places too; `None` for an Input of a value.
    pub fn stand_in_function(&self) -> Result<Option<DefaultFunction>> {
        slot_stand_in_function(&self.slot_of(self.id.clone(), &self.label)?)
    }

    /// The input it declares in its graph's interface, at `default`, the
    /// default set on it, or its type's where it holds none of its type:
    /// what an input of the UiNodes placing the graph is reset to, which
    /// placing the graph copies.
    pub fn interface_slot(&self, default: Option<&Value>) -> Result<InputSlot> {
        let mut slot = self.slot_of(self.id.clone(), &self.label)?;
        slot.default_function = self.stand_in_function()?;
        let data_type = DataType::Slot(self.slot_type.clone());
        let default = match default {
            Some(default) if data_type.holds(default) => Some(default.clone()),
            Some(_) | None => data_type.default_value(),
        };
        // A graph's Input is of one type, the same in both dimensions.
        for fields in slot.fields.iter_mut() {
            fields.default = default.clone();
            fields.editing_spec = self.editing_spec.clone();
        }
        Ok(slot)
    }

    /// The input `id`, labelled `label`, of its type, playing its part.
    fn slot_of(&self, id: SlotId, label: &str) -> Result<InputSlot> {
        let mut slot = input_slot(id, label, &self.slot_type)?;
        if let Some(part) = self.archetype_part {
            slot.contract.role = Some(Role::Archetype(part));
        }
        Ok(slot)
    }

    /// Whether a value sets its default: not an image's, which shows the function standing in
    /// for it ([`Self::stand_in_function`]) until a wire into its graph's input replaces it.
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
    /// colour ValueType `shown` says, its ValueType declared otherwise.
    pub fn interface_slot(&self, shown: Option<ShownValueType>) -> Result<OutputSlot> {
        let mut slot = self.interface_slot_without_part(shown)?;
        if let Some(part) = self.archetype_part {
            slot.contract.role = Some(Role::Archetype(part));
        }
        Ok(slot)
    }

    /// The output it declares in its graph's interface where its graph returns `function`
    /// ([`crate::graph_scene::returned_code_type`]): computed by code in the encoding it is
    /// computed in inside the graph, its caller composing it where it reads it.
    pub fn returned_function_slot(&self, function: &ValueFunctionType) -> Result<OutputSlot> {
        let mut contract = OutputSlotContract::computed_by_code(
            self.id.clone(),
            function.leaf_type(),
            function.encoding,
        );
        if let Some(part) = self.archetype_part {
            contract.role = Some(Role::Archetype(part));
        }
        Ok(OutputSlot::new(contract).with_label(Some(self.label.to_owned()), None))
    }

    /// [`Self::interface_slot`], playing no part of its graph's archetype.
    fn interface_slot_without_part(&self, shown: Option<ShownValueType>) -> Result<OutputSlot> {
        let Some(shown) = shown else {
            return output_slot(self.id.clone(), &self.label, &self.slot_type);
        };
        let leaf = leaf_type(&self.slot_type)?;
        let slot = match shown {
            ShownValueType::Fixed(value_type) => {
                let slot_type = LeafType::new(value_type, leaf.form().clone(), leaf.wrappers())?;
                return output_slot(self.id.clone(), &self.label, &SlotType::Leaf(slot_type));
            }
            ShownValueType::Of(input) => OutputSlot::new(OutputSlotContract::value_type_of(
                self.id.clone(),
                input,
                leaf.clone(),
            )),
        };
        Ok(slot.with_label(Some(self.label.to_owned()), None))
    }

    /// The colour ValueType it shows with `wired` wired into it, as its pin binds
    /// it (`Interface::bind`): `None` for an output of no image of any
    /// colour, or one wired what it does not take.
    pub fn shown_value_type(&self, wired: Option<SlotType>) -> Option<ValueType> {
        let pin = self.ui_node_pin().ok()?;
        if !pin.contract.is_generic() {
            return None;
        }
        let interface = Interface {
            inputs: vec![pin],
            outputs: Vec::new(),
        };
        // Only the ValueType it binds is asked, which no encoding changes.
        let bound_types = (interface)
            .bind(None, |_| wired.clone().map(Arriving::encoding_unknown))
            .ok()?;
        let bound = bound_types.type_of(&graph_ui_node_pin_id())?;
        bound.as_leaf().map(|leaf| *leaf.value_type())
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
/// `Radiance` is any colour, bound to the ValueType of what is wired into it
/// (`Interface::bind`): a graph showing a PNG gives a `Color`.
fn input_slot(id: SlotId, label: &str, slot_type: &SlotType) -> Result<InputSlot> {
    let leaf = leaf_type(slot_type)?;
    let contract = if is_image_function_of_any_colour(leaf) {
        let any_colour = Generic::any_colour_of(&id)?;
        InputSlotContract::new(id, leaf.clone(), function_of_a_position_2d_accepts(leaf)?)
            .generic_over(any_colour)
    } else {
        InputSlotContract::new(id, leaf.clone(), accepts(leaf)?)
    };
    Ok(InputSlot::new(contract).with_label(Some(label.to_owned()), None))
}

/// Whether a graph's input or output of type `leaf` is an ImageFunction of any
/// colour: declared of `Radiance`, the widest colour ValueType.
fn is_image_function_of_any_colour(leaf: &LeafType) -> bool {
    leaf.is_function_of_a_position_2d() && *leaf.value_type() == ValueType::Radiance
}

/// What a graph's input or Output of type `leaf`, a function of a `Position2D`, accepts: every
/// encoding of its ValueType - or, of any colour, of the colour ValueType it is bound to - so a
/// function enters or leaves the graph as it arrives, converted only to remove an alpha its type
/// has not, or into another ValueType. The first of each list is what such a conversion targets: a
/// colour its alpha premultiplied, in linear light. An unsupported error for a function of another
/// ValueType than a colour, a number, a percentage or an opacity.
pub(crate) fn function_of_a_position_2d_accepts(leaf: &LeafType) -> Result<AcceptedEncodings> {
    let value_type = *leaf.value_type();
    if value_type.is_color() {
        let alpha = if leaf.wrappers().with_alpha {
            AlphaEncoding::Premultiplied
        } else {
            AlphaEncoding::Opaque
        };
        let mut accepts = ColorAccepts::every_color(alpha);
        if value_type == ValueType::Radiance {
            accepts.radiance = accepts.color.as_ref().map(|color| RadianceParts {
                alphas: color.alphas.clone(),
            });
        }
        return Ok(AcceptedEncodings::Color(accepts));
    }
    let encoding = match value_type {
        ValueType::Percentage => Encoding::Percentage,
        ValueType::Opacity => Encoding::Opacity,
        ValueType::Number => Encoding::Number,
        value_type => return Err(unsupported_error!("an image of {value_type:?}")),
    };
    Ok(AcceptedEncodings::only(encoding))
}

/// An output `id` of type `slot_type`, labelled `label`: an output of a
/// graph's interface, or the pin of its Input or Value UiNode.
fn output_slot(id: SlotId, label: &str, slot_type: &SlotType) -> Result<OutputSlot> {
    let leaf = leaf_type(slot_type)?;
    let slot = OutputSlot::new(OutputSlotContract::new(id, leaf.clone(), produces(leaf)?));
    Ok(slot.with_label(Some(label.to_owned()), None))
}

/// A UiNode intrinsic to a scene the user places, as the nodes menu offers it.
pub struct IntrinsicUiNodeEntry {
    /// What a command names it by: "value.number", "input.image",
    /// "input.current_time". Stable, unlike its name.
    pub id: String,
    /// What the menu shows: "Number", "Image Input", "Time Input".
    pub name: String,
    pub kind: UiNodeKind,
    /// Whether the menu offers it. One it does not is still placed by its id,
    /// and opens where a project placed it.
    pub listed: bool,
    /// What the menu says of it, and the words its search finds it by.
    pub metadata: EntryMetadata,
}

/// The UiNodes intrinsic to a scene the user places: a Value per value type,
/// named by it ("Number"); an Input per value type and Image ("Number
/// Input"), then the inherited inputs ("Time Input"); an Output per value
/// type and Image ("Number Output"); the Math Expression; Audio Levels; a particle scene's Table of
/// particles, one per use ("Particles from Table"). Each Input, Output and Value labelled by its
/// type, its default the type's. Built once.
pub fn intrinsic_ui_node_entries() -> &'static [IntrinsicUiNodeEntry] {
    static ENTRIES: LazyLock<Vec<IntrinsicUiNodeEntry>> =
        LazyLock::new(build_intrinsic_ui_node_entries);
    &ENTRIES
}

fn build_intrinsic_ui_node_entries() -> Vec<IntrinsicUiNodeEntry> {
    let values = value_types();
    let mut entries: Vec<IntrinsicUiNodeEntry> = values
        .iter()
        .map(|(value_type, slot_type)| IntrinsicUiNodeEntry {
            id: format!("value.{}", value_type.id()),
            name: value_type.label().to_owned(),
            kind: UiNodeKind::Value(ValueDeclaration {
                label: value_type.label().to_owned(),
                slot_type: slot_type.clone(),
                editing_spec: EditingSpec::default(),
            }),
            listed: true,
            metadata: EntryMetadata::default(),
        })
        .collect();
    let value_inputs = values
        .iter()
        // "Date Input" is the inherited one: the date the scene is shown at.
        .filter(|(value_type, _)| *value_type != ValueType::Date)
        .map(|(value_type, slot_type)| (Some(*value_type), slot_type.clone()))
        .chain(std::iter::once((None, SlotType::RADIANCE_IMAGE)));
    for (value_type, slot_type) in value_inputs {
        let (id, label) = type_id_and_label(value_type);
        entries.push(IntrinsicUiNodeEntry {
            id: format!("input.{id}"),
            name: format!("{label} Input"),
            kind: UiNodeKind::Input(InputDeclaration {
                id: SlotId::normalized_from(label),
                label: label.to_owned(),
                slot_type,
                editing_spec: EditingSpec::default(),
                archetype_part: None,
            }),
            listed: true,
            metadata: EntryMetadata::default(),
        });
    }
    for role in [
        InheritedRole::Clock(ClockRole::CurrentTime),
        InheritedRole::CurrentDate,
        InheritedRole::render_size(),
    ] {
        entries.push(IntrinsicUiNodeEntry {
            id: format!("input.{}", role.slot_id()),
            name: inherited_input_name(&role),
            kind: UiNodeKind::InheritedInput(InheritedInputDeclaration { role }),
            listed: true,
            metadata: EntryMetadata::default(),
        });
    }
    let outputs = values
        .iter()
        .map(|(value_type, slot_type)| (Some(*value_type), slot_type.clone()))
        .chain(std::iter::once((None, SlotType::RADIANCE_IMAGE)));
    for (value_type, slot_type) in outputs {
        let (id, label) = type_id_and_label(value_type);
        entries.push(IntrinsicUiNodeEntry {
            id: format!("output.{id}"),
            name: format!("{label} Output"),
            kind: UiNodeKind::Output(OutputDeclaration {
                id: SlotId::normalized_from(label),
                label: label.to_owned(),
                slot_type,
                archetype_part: None,
            }),
            listed: true,
            metadata: EntryMetadata::default(),
        });
    }
    entries.push(IntrinsicUiNodeEntry {
        id: "math.expression".to_owned(),
        name: "Math Expression".to_owned(),
        kind: UiNodeKind::Expression(ExpressionDeclaration::new("a + b", ValueType::Number)),
        listed: true,
        metadata: EntryMetadata::default(),
    });
    entries.push(IntrinsicUiNodeEntry {
        id: "audio.levels".to_owned(),
        name: "Audio Levels".to_owned(),
        kind: UiNodeKind::AudioLevels(AudioBands::default()),
        listed: true,
        metadata: EntryMetadata {
            keywords: ["bass", "kick", "beat", "volume", "loudness", "band", "frequency", "fft"]
                .map(str::to_owned)
                .into(),
            description: Some(
                "Each band from 0, at the floor, to 1, at full scale. Tip: drag its bands over the spectrum in the Inspector.".to_owned(),
            ),
            ..EntryMetadata::default()
        },
    });
    for table_use in TableUse::iter() {
        let id = match table_use {
            TableUse::Population => "particles.from_table",
            TableUse::Spawner => "particles.spawn_from_table",
        };
        entries.push(IntrinsicUiNodeEntry {
            id: id.to_owned(),
            name: table_use.name().to_owned(),
            kind: table_use.kind(),
            // Spawn from Table is unlisted: spawning every row at every frame, it grows a pool
            // without bound under a Table of an image's pixels. Spawn from Image is the spawner
            // to place (`353-On First Frame.md`).
            // TODO(Particles) a listed Table spawner again, spawning its rows once each or on an
            // event (`Particle.md`), for a deaths Table's fireworks.
            listed: table_use != TableUse::Spawner,
            metadata: EntryMetadata::default(),
        });
    }
    entries
}

/// The entry of the UiNode intrinsic to a scene whose
/// [`IntrinsicUiNodeEntry::id`] is `id`.
pub fn intrinsic_ui_node_entry(id: &str) -> Option<&'static IntrinsicUiNodeEntry> {
    intrinsic_ui_node_entries()
        .iter()
        .find(|entry| entry.id == id)
}

/// What the UiNode reading the inherited input `role` is called: "Time
/// Input".
pub fn inherited_input_name(role: &InheritedRole) -> String {
    format!("{} Input", role.label())
}

/// The id and the label of `value_type`, or of an image for `None`.
fn type_id_and_label(value_type: Option<ValueType>) -> (&'static str, &'static str) {
    match value_type {
        Some(value_type) => (value_type.id(), value_type.label()),
        None => ("image", "Image"),
    }
}

/// Each ValueType a graph's input, output or value may be: one with a
/// `LeafType::value_storage` and a default value. A colour is offered
/// with its alpha.
fn value_types() -> Vec<(ValueType, SlotType)> {
    ValueType::iter()
        .filter_map(|value_type| {
            let leaf = LeafType::single(value_type);
            [leaf.clone(), leaf.with_alpha()]
                .into_iter()
                .find_map(|leaf| {
                    leaf.value_storage().ok()?;
                    let slot_type = SlotType::Leaf(leaf);
                    DataType::Slot(slot_type.clone()).default_value()?;
                    Some((value_type, slot_type))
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
fn leaf_type(slot_type: &SlotType) -> Result<&LeafType> {
    slot_type.as_leaf().ok_or_else(|| {
        unsupported_error!("an input or output of a graph that is a Bundle ({slot_type})")
    })
}

/// What a graph's input of type `leaf` accepts: a value in the 64-bit form the CPU holds values
/// in, a function of a `Position2D` as it arrives ([`function_of_a_position_2d_accepts`]). What
/// arrives in another is converted at the call.
fn accepts(leaf: &LeafType) -> Result<AcceptedEncodings> {
    if leaf.is_function_of_a_position_2d() {
        return function_of_a_position_2d_accepts(leaf);
    }
    Ok(AcceptedEncodings::only(value_encoding(leaf)?))
}

/// What a graph's output of type `leaf` produces: a value as [`accepts`] takes it, a function of a
/// `Position2D` in whatever encoding reaches its Output UiNode, which the data carries.
fn produces(leaf: &LeafType) -> Result<ProducedEncoding> {
    Ok(if leaf.is_function_of_a_position_2d() {
        ProducedEncoding::AtRuntime
    } else {
        ProducedEncoding::Fixed(Held::Value(value_encoding(leaf)?))
    })
}

/// The encoding a graph's input or output of a single value of `leaf` holds it in.
pub(crate) fn value_encoding(leaf: &LeafType) -> Result<Encoding> {
    match leaf.form() {
        Form::Value => Ok(leaf.value_storage()?.encoding()),
        Form::Function { .. } | Form::List => Err(unsupported_error!(
            "an input or output of a graph of type {}",
            SlotType::Leaf(leaf.clone())
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each UiNode the menu offers has its pins, an id and a name of its
    /// own: a value type the graph format cannot declare is not offered.
    #[test]
    fn each_intrinsic_ui_node_entry_has_its_pins_and_an_id_and_a_name_of_its_own() {
        let entries = intrinsic_ui_node_entries();
        for entry in entries {
            let interface = entry.kind.own_interface().unwrap();
            assert!(interface.is_ok(), "{}", entry.name);
            assert_eq!(
                intrinsic_ui_node_entry(&entry.id).map(|found| &found.kind),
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
            assert!(intrinsic_ui_node_entry(id).is_some(), "{id}");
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
        let value = &intrinsic_ui_node_entry("value.number").unwrap().kind;
        let input = &intrinsic_ui_node_entry("input.number").unwrap().kind;
        assert!(value.to_local_value().is_none());
        assert!(input.to_input(&[]).is_none());
        assert!(value.to_input(&[]).is_some());
        assert!(input.to_local_value().is_some());
    }

    /// A Value and an Input of a value hold it on an input of their own,
    /// under one id, which no wire feeds; an Input of an image holds none.
    #[test]
    fn a_value_and_an_input_s_default_are_an_input_no_wire_feeds() {
        let held = |id: &str| {
            let interface = intrinsic_ui_node_entry(id)
                .unwrap()
                .kind
                .own_interface()
                .unwrap()
                .unwrap();
            interface.input(VALUE_INPUT).map(|slot| {
                let has_default = slot.fields(Dimension::Two).default.is_some();
                (slot.contract.feeding.takes_a_wire(), has_default)
            })
        };
        assert_eq!(held("value.number"), Some((false, true)));
        assert_eq!(held("input.number"), Some((false, true)));
        assert_eq!(held("input.image"), None);
        let image = &intrinsic_ui_node_entry("input.image").unwrap().kind;
        assert!(image.to_local_value().is_none());
    }
}
