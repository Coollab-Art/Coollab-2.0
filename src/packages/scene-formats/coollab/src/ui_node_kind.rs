//! What a UiNode of the graph format is: the call of a scene, one of its
//! graph's own inputs or outputs, which make the graph's interface
//! (`graph_scene`), a value local to its graph, a Math Expression, Audio Levels - and in a
//! particle scene (`particle_scene`), a particle rule, or a Table of its particles: their
//! population, or a spawner of a particle per row.
//! What the document stores of it, and what the lowering matches on.

use crate::HeldRule;
use crate::default_function::slot_stand_in_function;
use crate::ui_graph::NodeId;
use crate::{AudioBands, ExpressionDeclaration};
use compiler::ir::ValueFunctionType;
use compiler::particles::Dimension;
use runtime::ValueKey;
use runtime::operations::prelude::DataType;
use scene_format::{EntryMetadata, InterfaceState, SceneId};
use scene_format::{
    InlineSource, NestedPlacement, Placed, PlacedAs, Scene, ScenePlacement, ScenePlacementId,
};
use serde::{Deserialize, Serialize};
use slots::prelude::Value;
use slots::{
    AcceptedEncodings, AlphaEncoding, ArchetypePart, Arriving, BundleContract, ClockRole,
    ColorAccepts, DefaultFunction, EditingSpec, Encoding, Form, Generic, Held, InheritedRole,
    InputSlot, InputSlotContract, Interface, LeafType, OutputSlot, OutputSlotContract,
    ProducedEncoding, RadianceParts, Role, SlotId, SlotPath, SlotType, ValueType,
};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, LazyLock};
use strum::IntoEnumIterator;
use utils::{Error, OptionExt, Result, internal_error, unsupported_error, user_error};

/// What a UiNode is, `P` holding what it places where it places a scene: its placement
/// ([`UiNodeKind`]), or what a document stores of it ([`StoredKind`]). The questions only what it
/// places answers ([`HoldsPlaced`]) are answered once, for both.
#[derive(Clone, Debug, PartialEq)]
pub enum UiNodeKindOf<P> {
    /// Places a scene: a scene of the project (a copy of a library entry, a scene the user
    /// imported, or another graph) as a scene or a pack, a rule, or a scene only it holds (a Math
    /// Expression, Audio Levels) - as its [`Placed`] says.
    Placement(P),
    /// One of its graph's inputs: what a graph placing it wires into the
    /// input, or sets on it. Its one output pin ([`GRAPH_UI_NODE_PIN`]) gives it
    /// to the UiNodes inside; shown on its own, its graph gives the default
    /// set on its input [`VALUE_INPUT`], which placing the graph copies
    /// onto the UiNode placing it - or, an Input of an image, the function standing in for its
    /// graph's input, nested in its input [`DEFAULT_FUNCTION_INPUT`].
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
    /// A Table wired into its one input pin ([`GRAPH_UI_NODE_PIN`]) whose
    /// rows are a particle scene's particles, each column playing a role
    /// giving them their starting value of that attribute: a fixed
    /// population, or a spawner at each frame ([`TableUse`]). Only in a
    /// particle scene.
    // TODO(Particles) fireworks in the editor: another particle scene's deaths Table wired into a
    // spawner, once a scene takes a Table input - no Input UiNode holds a Table yet.
    TableOfParticles(TableOfParticlesDeclaration),
}

/// What a UiNode is. Each variant's fields are what the user authored on it:
/// changing one recompiles the graph holding it, except an editing spec,
/// which only re-derives its interface ([`Self::interface_only_hash`]), and the values `A` set on
/// a placement's inputs, which its holder hashes. Not the value
/// a Value holds, nor an Input's default: each is the value set on an input
/// of its own no wire feeds ([`VALUE_INPUT`]), kept with the values set on
/// any UiNode's inputs.
pub type UiNodeKind<A = CompileTimeValues> = UiNodeKindOf<Placement<A>>;

/// What a UiNode is, as a document stores it and a menu offers it, before it is placed: what it
/// places alone, which the values set on a placement are kept beside. Written in the shape every
/// project wrote it in, and read from each (`StoredShape`).
pub type StoredKind = UiNodeKindOf<Placing>;

/// What a UiNode placing a scene places, and as what.
pub type Placing = Placed<InlineScene>;

/// What a kind holds of what it places: a placement, or what a document stores of one.
pub trait HoldsPlaced {
    fn placed(&self) -> &Placing;
    fn placed_mut(&mut self) -> &mut Placing;
}

impl HoldsPlaced for Placing {
    fn placed(&self) -> &Placing {
        self
    }

    fn placed_mut(&mut self) -> &mut Placing {
        self
    }
}

impl<A> HoldsPlaced for Placement<A> {
    fn placed(&self) -> &Placing {
        &self.placed
    }

    fn placed_mut(&mut self) -> &mut Placing {
        &mut self.placed
    }
}

/// The values set on the compile-time inputs of a placement (a rule's `drive_<role>` toggles), by
/// slot: compiled into what it compiles to, so changing one recompiles. One not set takes its
/// slot's default.
pub type CompileTimeValues = BTreeMap<SlotId, Value>;

/// A scene placed by a UiNode, setting the values `A` on its inputs.
pub type Placement<A = CompileTimeValues> = ScenePlacement<InlineScene, A>;

/// A placement nested in an input of another, as the function placed there.
pub type NestedUiPlacement<A = CompileTimeValues> = NestedPlacement<InlineScene, A>;

/// A scene only the UiNode placing it holds, made from what the user typed on it.
#[derive(Clone, Debug, Hash, PartialEq)]
pub enum InlineScene {
    /// A Math Expression: the WGSL expression typed on it, a Number input per name it reads
    /// ([`ExpressionDeclaration`]), placed as the Brick it makes.
    Expression(ExpressionDeclaration),
    /// Audio Levels: how loud each of its bands of frequencies is, a Number output per band
    /// ([`AudioBands`]).
    AudioLevels(AudioBands),
}

impl InlineSource for InlineScene {
    fn scene(&self, id: SceneId) -> Result<Scene> {
        match self {
            InlineScene::Expression(expression) => expression.scene(id),
            InlineScene::AudioLevels(bands) => bands.scene(id),
        }
    }
}

impl InlineScene {
    /// Its pins: those of the scene it makes.
    pub fn interface(&self) -> Result<Interface> {
        match self {
            InlineScene::Expression(expression) => expression.interface(),
            InlineScene::AudioLevels(bands) => bands.interface(),
        }
    }

    /// What the user knows it as.
    pub fn name(&self) -> String {
        match self {
            InlineScene::Expression(expression) => expression.code().trim().to_owned(),
            InlineScene::AudioLevels(_) => "Audio Levels".to_owned(),
        }
    }
}

impl StoredKind {
    /// Running the project's scene `scene` (`PlacedAs::Scene`).
    pub fn placing_scene(scene: SceneId) -> Self {
        UiNodeKindOf::Placement(Placed::Scene(scene, PlacedAs::Scene))
    }

    /// The particle scene `scene` packed in a particle scene (`PlacedAs::Pack`).
    pub fn placing_pack(scene: SceneId) -> Self {
        UiNodeKindOf::Placement(Placed::Scene(scene, PlacedAs::Pack))
    }

    /// The rule the project's entry `entry` holds, placed in a particle scene.
    pub fn placing_rule(entry: SceneId) -> Self {
        UiNodeKindOf::Placement(Placed::Rule(entry))
    }

    /// The Math Expression `expression`.
    pub fn expression(expression: ExpressionDeclaration) -> Self {
        UiNodeKindOf::Placement(Placed::Inline(InlineScene::Expression(expression)))
    }

    /// Audio Levels of `bands`.
    pub fn audio_levels(bands: AudioBands) -> Self {
        UiNodeKindOf::Placement(Placed::Inline(InlineScene::AudioLevels(bands)))
    }

    /// The kind it stores, its placement `id`, labelled `label`, setting `values` on its inputs.
    pub fn into_kind<A>(
        self,
        id: ScenePlacementId,
        label: impl Into<String>,
        values: A,
    ) -> UiNodeKind<A> {
        match self {
            UiNodeKindOf::Placement(placed) => {
                UiNodeKindOf::Placement(ScenePlacement::new(id, label, placed, values))
            }
            UiNodeKindOf::Input(input) => UiNodeKindOf::Input(input),
            UiNodeKindOf::InheritedInput(input) => UiNodeKindOf::InheritedInput(input),
            UiNodeKindOf::Output(output) => UiNodeKindOf::Output(output),
            UiNodeKindOf::Value(value) => UiNodeKindOf::Value(value),
            UiNodeKindOf::TableOfParticles(table) => UiNodeKindOf::TableOfParticles(table),
        }
    }

    /// The UiNode intrinsic to its scene it stores; `None` for one placing a scene or a rule.
    pub fn intrinsic<A>(&self) -> Option<UiNodeKind<A>> {
        Some(match self {
            UiNodeKindOf::Input(input) => UiNodeKindOf::Input(input.clone()),
            UiNodeKindOf::InheritedInput(input) => UiNodeKindOf::InheritedInput(input.clone()),
            UiNodeKindOf::Output(output) => UiNodeKindOf::Output(output.clone()),
            UiNodeKindOf::Value(value) => UiNodeKindOf::Value(value.clone()),
            UiNodeKindOf::TableOfParticles(table) => UiNodeKindOf::TableOfParticles(table.clone()),
            UiNodeKindOf::Placement(_) => return None,
        })
    }
}

/// Every shape a project stored a [`StoredKind`] in: what it is written as, and read from.
#[derive(Serialize, Deserialize)]
enum StoredShape {
    Scene(PlacedScene),
    Input(InputDeclaration),
    InheritedInput(InheritedInputDeclaration),
    Output(OutputDeclaration),
    Value(ValueDeclaration),
    Rule(RuleCall),
    TableOfParticles(TableOfParticlesDeclaration),
    Expression(ExpressionDeclaration),
    AudioLevels(AudioBands),
}

/// A scene placed by a UiNode, as [`StoredShape`] stores it.
#[derive(Serialize, Deserialize)]
struct PlacedScene {
    scene: SceneId,
    placed_as: StoredPlacedAs,
}

/// [`PlacedAs`] as [`StoredShape`] stores it, a rule placed as a scene's mode included, which no
/// build wrote but an older one could read.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum StoredPlacedAs {
    Scene,
    Pack,
    Rule,
}

/// A rule placed by a UiNode, as [`StoredShape`] stores it.
#[derive(Serialize, Deserialize)]
struct RuleCall {
    entry: SceneId,
}

impl From<StoredShape> for StoredKind {
    fn from(shape: StoredShape) -> Self {
        match shape {
            StoredShape::Scene(PlacedScene { scene, placed_as }) => match placed_as {
                StoredPlacedAs::Scene => StoredKind::placing_scene(scene),
                StoredPlacedAs::Pack => StoredKind::placing_pack(scene),
                StoredPlacedAs::Rule => StoredKind::placing_rule(scene),
            },
            StoredShape::Rule(RuleCall { entry }) => StoredKind::placing_rule(entry),
            StoredShape::Expression(expression) => StoredKind::expression(expression),
            StoredShape::AudioLevels(bands) => StoredKind::audio_levels(bands),
            StoredShape::Input(input) => UiNodeKindOf::Input(input),
            StoredShape::InheritedInput(input) => UiNodeKindOf::InheritedInput(input),
            StoredShape::Output(output) => UiNodeKindOf::Output(output),
            StoredShape::Value(value) => UiNodeKindOf::Value(value),
            StoredShape::TableOfParticles(table) => UiNodeKindOf::TableOfParticles(table),
        }
    }
}

impl From<StoredKind> for StoredShape {
    fn from(kind: StoredKind) -> Self {
        match kind {
            UiNodeKindOf::Placement(Placed::Scene(scene, placed_as)) => {
                let placed_as = match placed_as {
                    PlacedAs::Scene => StoredPlacedAs::Scene,
                    PlacedAs::Pack => StoredPlacedAs::Pack,
                };
                StoredShape::Scene(PlacedScene { scene, placed_as })
            }
            UiNodeKindOf::Placement(Placed::Rule(entry)) => StoredShape::Rule(RuleCall { entry }),
            UiNodeKindOf::Placement(Placed::Inline(InlineScene::Expression(expression))) => {
                StoredShape::Expression(expression)
            }
            UiNodeKindOf::Placement(Placed::Inline(InlineScene::AudioLevels(bands))) => {
                StoredShape::AudioLevels(bands)
            }
            UiNodeKindOf::Input(input) => StoredShape::Input(input),
            UiNodeKindOf::InheritedInput(input) => StoredShape::InheritedInput(input),
            UiNodeKindOf::Output(output) => StoredShape::Output(output),
            UiNodeKindOf::Value(value) => StoredShape::Value(value),
            UiNodeKindOf::TableOfParticles(table) => StoredShape::TableOfParticles(table),
        }
    }
}

impl Serialize for StoredKind {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        StoredShape::from(self.clone()).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for StoredKind {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        StoredShape::deserialize(deserializer).map(StoredKind::from)
    }
}

/// What the pins of a UiNode come from ([`UiNodeKindOf::pins_from`]).
pub enum PinsFrom {
    /// The project's scene it places.
    Scene(SceneId),
    /// The project's rule it places.
    Rule(SceneId),
    /// Its own, one pin each, or why it can have none (a Bundle's): those of the scene it holds,
    /// for a placement of one.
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
/// shown on its own, a placement nested in it, placed as its graph's input places one while
/// nothing is wired into it. Only that placement feeds it (`Feeding::Owned`). See
/// `309-Default Functions.md`.
pub const DEFAULT_FUNCTION_INPUT: &str = "default_function";

/// The kinds of scene a user authors: what decides which UiNodes and placements it may hold, and
/// how it compiles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, strum::EnumIter)]
#[serde(rename_all = "snake_case")]
pub enum AuthoredSceneKind {
    /// A node graph (`GraphScene`), its Output UiNodes its outputs.
    Graph,
    /// A particle system (`ParticleScene`), its outputs implicit.
    Particles,
    /// A grid of placements (`SwitcherScene`), its clips and what its layers nest: no UiNode
    /// of its own.
    Switcher,
}

impl AuthoredSceneKind {
    /// What the user reads it as.
    pub fn label(self) -> &'static str {
        match self {
            AuthoredSceneKind::Graph => "Node graph",
            AuthoredSceneKind::Particles => "Particles",
            AuthoredSceneKind::Switcher => "Switcher",
        }
    }
}

/// What placing an entry of a project or a library needs to know of it, as its holder derived it:
/// a scene, or a Brick playing simulation roles - a rule, which a particle scene places as one,
/// and a node graph as a scene when it wires one of its outputs.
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
    ) -> Result<StoredKind> {
        Ok(if self.is_placed_as_rule_in(scene_kind)? {
            StoredKind::placing_rule(entry)
        } else {
            StoredKind::placing_scene(entry)
        })
    }

    /// Whether a scene of `scene_kind` places it as a rule - a particle scene a rule - else as a
    /// scene: a user error for a rule a node graph or a Switcher cannot place.
    pub fn is_placed_as_rule_in(&self, scene_kind: AuthoredSceneKind) -> Result<bool> {
        match scene_kind {
            AuthoredSceneKind::Particles => Ok(self.is_rule()),
            AuthoredSceneKind::Graph | AuthoredSceneKind::Switcher
                if self.can_be_placed_as_scene() =>
            {
                Ok(false)
            }
            AuthoredSceneKind::Graph | AuthoredSceneKind::Switcher => {
                Err(rule_placed_as_a_scene_error(scene_kind))
            }
        }
    }

    /// The dimension a UiNode placing it at `target` binds its pins following the dimension to:
    /// a particle scene's, for a rule ([`Self::is_placed_as_rule_in`]); `None` for a scene, bound
    /// to what is wired into it.
    pub fn rule_dimension(&self, target: PlacementTarget) -> Result<Option<Dimension>> {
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

/// The user error of placing a rule as a scene in a scene of `kind`, which reads none of its
/// outputs.
pub fn rule_placed_as_a_scene_error(kind: AuthoredSceneKind) -> Error {
    match kind {
        AuthoredSceneKind::Graph => {
            user_error!("a node graph wires none of this particle rule's outputs")
                .fix("place it in a particle scene")
        }
        AuthoredSceneKind::Particles => {
            user_error!("a particle scene places a particle rule as a rule, not as a scene")
                .fix("place it again from the nodes menu")
        }
        AuthoredSceneKind::Switcher => user_error!("a Switcher places no particle rule")
            .fix("place it in a particle scene, and that scene in a cell"),
    }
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
    pub fn kind(self) -> StoredKind {
        UiNodeKindOf::TableOfParticles(TableOfParticlesDeclaration { table_use: self })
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
    /// graph was made from: it locks the UiNode ([`UiNodeKindOf::is_locked`]).
    /// A copy of it plays none ([`UiNodeKindOf::clear_archetype_part`]).
    pub archetype_part: Option<ArchetypePart>,
}

/// An inherited input of a graph, as its Time, Date, Render Size or Render Aspect Ratio Input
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

impl<A> UiNodeKind<A> {
    /// The same UiNode, its placement setting `values` and nesting nothing: what is nested in it
    /// sets values of its own, which its holder nests ([`ScenePlacement::with_values`]).
    pub fn with_values<B>(&self, values: B) -> UiNodeKind<B> {
        match self {
            UiNodeKindOf::Placement(placement) => {
                UiNodeKindOf::Placement(placement.with_values(values))
            }
            UiNodeKindOf::Input(input) => UiNodeKindOf::Input(input.clone()),
            UiNodeKindOf::InheritedInput(input) => UiNodeKindOf::InheritedInput(input.clone()),
            UiNodeKindOf::Output(output) => UiNodeKindOf::Output(output.clone()),
            UiNodeKindOf::Value(value) => UiNodeKindOf::Value(value.clone()),
            UiNodeKindOf::TableOfParticles(table) => UiNodeKindOf::TableOfParticles(table.clone()),
        }
    }

    /// What a document stores of it.
    pub fn to_stored(&self) -> StoredKind {
        match self {
            UiNodeKindOf::Placement(placement) => UiNodeKindOf::Placement(placement.placed.clone()),
            UiNodeKindOf::Input(input) => UiNodeKindOf::Input(input.clone()),
            UiNodeKindOf::InheritedInput(input) => UiNodeKindOf::InheritedInput(input.clone()),
            UiNodeKindOf::Output(output) => UiNodeKindOf::Output(output.clone()),
            UiNodeKindOf::Value(value) => UiNodeKindOf::Value(value.clone()),
            UiNodeKindOf::TableOfParticles(table) => UiNodeKindOf::TableOfParticles(table.clone()),
        }
    }

    /// The scene it places, with what is set on it; `None` for a UiNode intrinsic to the scene.
    pub fn placement(&self) -> Option<&Placement<A>> {
        let UiNodeKindOf::Placement(placement) = self else {
            return None;
        };
        Some(placement)
    }

    /// As [`Self::placement`], to edit.
    pub fn placement_mut(&mut self) -> Option<&mut Placement<A>> {
        let UiNodeKindOf::Placement(placement) = self else {
            return None;
        };
        Some(placement)
    }

    /// What errors and profiles call it, were it the UiNode `id`: its placement's label, or its
    /// name and its id.
    pub fn label(&self, id: impl std::fmt::Display) -> Cow<'_, str> {
        match self.placement() {
            Some(placement) => Cow::Borrowed(&placement.label),
            None => Cow::Owned(format!("{} #{id}", self.name(|entry| entry.to_string()))),
        }
    }
}

impl<P: HoldsPlaced> UiNodeKindOf<P> {
    /// What it places, and as what; `None` for a UiNode intrinsic to the scene.
    pub fn placed(&self) -> Option<&Placing> {
        let UiNodeKindOf::Placement(placement) = self else {
            return None;
        };
        Some(placement.placed())
    }

    /// The scene only it holds, made from what the user typed on it; `None` for any other.
    pub fn inline(&self) -> Option<&InlineScene> {
        self.placed()?.inline()
    }

    /// As [`Self::inline`], to edit.
    pub fn inline_mut(&mut self) -> Option<&mut InlineScene> {
        let UiNodeKindOf::Placement(placement) = self else {
            return None;
        };
        placement.placed_mut().inline_mut()
    }

    /// The project's entry it places: the scene it runs, or its rule's - the one whose inputs it
    /// takes, whose defaults it nests in its inputs left unwired (`ui_graph::defaults_to_place`).
    /// `None` for a UiNode intrinsic to the scene, and for one placing a scene only it holds.
    pub fn placed_entry(&self) -> Option<SceneId> {
        self.placed()?.placed_entry()
    }

    /// Whether a scene of `kind` may hold it: a rule and a Table of
    /// particles only a particle scene, an Output only a graph scene, whose
    /// outputs are its Output UiNodes; a Switcher only a placement of a scene.
    pub fn may_be_placed_in(&self, kind: AuthoredSceneKind) -> bool {
        match self {
            UiNodeKindOf::Placement(placement) => match placement.placed() {
                Placed::Rule(_) => kind == AuthoredSceneKind::Particles,
                Placed::Scene(..) | Placed::Inline(_) => true,
            },
            UiNodeKindOf::TableOfParticles(_) => kind == AuthoredSceneKind::Particles,
            UiNodeKindOf::Output(_) => kind == AuthoredSceneKind::Graph,
            UiNodeKindOf::Input(_) | UiNodeKindOf::InheritedInput(_) | UiNodeKindOf::Value(_) => {
                match kind {
                    AuthoredSceneKind::Graph | AuthoredSceneKind::Particles => true,
                    AuthoredSceneKind::Switcher => false,
                }
            }
        }
    }

    /// The rule it places; `None` for the other kinds.
    pub fn rule(&self) -> Option<SceneId> {
        self.placed()?.rule()
    }

    /// The id of the input or output of its graph it declares; `None` for
    /// a UiNode placing a scene or a rule, reading an inherited input,
    /// holding a value, or a Table of particles.
    pub fn slot_id(&self) -> Option<&SlotId> {
        match self {
            UiNodeKindOf::Placement(_)
            | UiNodeKindOf::InheritedInput(_)
            | UiNodeKindOf::Value(_)
            | UiNodeKindOf::TableOfParticles(_) => None,
            UiNodeKindOf::Input(input) => Some(&input.id),
            UiNodeKindOf::Output(output) => Some(&output.id),
        }
    }

    /// The same UiNode, the id it declares minted again from its label when
    /// `taken` holds it: what pasting it beside itself does.
    pub fn with_slot_id_not_in(mut self, taken: &[SlotId]) -> Self {
        let (id, label) = match &mut self {
            UiNodeKindOf::Placement(_)
            | UiNodeKindOf::InheritedInput(_)
            | UiNodeKindOf::Value(_)
            | UiNodeKindOf::TableOfParticles(_) => {
                return self;
            }
            UiNodeKindOf::Input(input) => (&mut input.id, &input.label),
            UiNodeKindOf::Output(output) => (&mut output.id, &output.label),
        };
        if taken.contains(id) {
            *id = SlotId::normalized_not_in(label, taken);
        }
        self
    }

    /// The project's scene it places, as a scene or a pack; `None` for a UiNode intrinsic to the
    /// scene, one placing a rule, and one placing a scene only it holds.
    pub fn scene(&self) -> Option<SceneId> {
        self.placed()?.scene()
    }

    /// The particle scene it packs; `None` for every other kind.
    pub fn packed(&self) -> Option<SceneId> {
        match self.placed()? {
            Placed::Scene(scene, PlacedAs::Pack) => Some(*scene),
            Placed::Scene(_, PlacedAs::Scene) | Placed::Rule(_) | Placed::Inline(_) => None,
        }
    }

    /// Whether a scene is placed for it, called: a project's, or one only it holds - never for a
    /// rule, which its particle scene compiles into its system.
    pub fn places_a_scene(&self) -> bool {
        self.placed().is_some_and(Placed::calls_a_scene)
    }

    /// The output it declares; `None` for the other kinds.
    pub fn as_output(&self) -> Option<&OutputDeclaration> {
        let UiNodeKindOf::Output(output) = self else {
            return None;
        };
        Some(output)
    }

    /// The same UiNode, placing the entries `rename` maps its own to: what
    /// moving it to another project does, where the entries have other ids.
    pub fn with_scenes_renamed(mut self, rename: impl Fn(SceneId) -> SceneId) -> Self {
        if let UiNodeKindOf::Placement(placement) = &mut self {
            placement.placed_mut().renamed(rename);
        }
        self
    }

    /// The slots of a UiNode intrinsic to the scene, as the interface of a scene
    /// it would place: an Output's one input pin, the one output pin of the
    /// others, each [`GRAPH_UI_NODE_PIN`], the input no wire feeds of a
    /// Value and of an Input of a value ([`VALUE_INPUT`]), the input of an Input of an image the
    /// placement nested in it feeds ([`DEFAULT_FUNCTION_INPUT`]), and the one input
    /// pin of a Table of particles - and those of a scene only its placement holds. `None` for a
    /// UiNode placing a scene or a rule of the project, whose slots are that scene's or that
    /// rule's.
    pub fn own_interface(&self) -> Option<Result<Interface>> {
        match self.pins_from() {
            PinsFrom::Own(interface) => Some(interface),
            PinsFrom::Scene(_) | PinsFrom::Rule(_) => None,
        }
    }

    /// What its pins come from: the scene or the rule it places, or its own interface
    /// ([`Self::own_interface`]).
    pub fn pins_from(&self) -> PinsFrom {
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
            UiNodeKindOf::Placement(placement) => match placement.placed() {
                Placed::Rule(entry) => return PinsFrom::Rule(*entry),
                Placed::Scene(scene, _) => return PinsFrom::Scene(*scene),
                Placed::Inline(inline) => inline.interface(),
            },
            UiNodeKindOf::TableOfParticles(_) => table_pin().map(|input| Interface {
                inputs: vec![input],
                outputs: Vec::new(),
            }),
            UiNodeKindOf::Input(input) => input.own_interface(),
            UiNodeKindOf::InheritedInput(input) => giving(None, Ok(input.ui_node_pin())),
            UiNodeKindOf::Value(value) => holding("Value", &value.slot_type, &value.editing_spec)
                .and_then(|held| giving(held, value.ui_node_pin())),
            UiNodeKindOf::Output(output) => output.ui_node_pin().map(|input| Interface {
                inputs: vec![input],
                outputs: Vec::new(),
            }),
        })
    }

    /// How the value set on its input [`VALUE_INPUT`] is edited: a
    /// Value's, or an Input's. `None` for the other kinds, and for an Input
    /// of an image, which no value sets.
    pub fn editing_spec(&self) -> Option<&EditingSpec> {
        match self {
            UiNodeKindOf::Value(value) => Some(&value.editing_spec),
            UiNodeKindOf::Input(input) if input.takes_a_value() => Some(&input.editing_spec),
            UiNodeKindOf::Input(_)
            | UiNodeKindOf::Placement(_)
            | UiNodeKindOf::InheritedInput(_)
            | UiNodeKindOf::Output(_)
            | UiNodeKindOf::TableOfParticles(_) => None,
        }
    }

    /// A Value UiNode as the Input of its graph whose default is its value,
    /// minted an id none of `taken` is; `None` for the other kinds. Its one
    /// pin keeps its id ([`GRAPH_UI_NODE_PIN`]), so its wires hold, and its
    /// input [`VALUE_INPUT`] too, so the value set on it does.
    pub fn to_input(&self, taken: &[SlotId]) -> Option<Self> {
        let UiNodeKindOf::Value(value) = self else {
            return None;
        };
        Some(UiNodeKindOf::Input(InputDeclaration {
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
    pub fn to_local_value(&self) -> Option<Self> {
        let UiNodeKindOf::Input(input) = self else {
            return None;
        };
        (input.takes_a_value() && !self.is_locked()).then(|| {
            UiNodeKindOf::Value(ValueDeclaration {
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
            UiNodeKindOf::Input(input) => input.archetype_part,
            UiNodeKindOf::Output(output) => output.archetype_part,
            UiNodeKindOf::Placement(_)
            | UiNodeKindOf::InheritedInput(_)
            | UiNodeKindOf::Value(_)
            | UiNodeKindOf::TableOfParticles(_) => None,
        }
    }

    /// Stops it playing a part, as a copy of it does, so a scene never gains
    /// a second UiNode playing one of its parts.
    pub fn clear_archetype_part(&mut self) {
        match self {
            UiNodeKindOf::Input(input) => input.archetype_part = None,
            UiNodeKindOf::Output(output) => output.archetype_part = None,
            UiNodeKindOf::Placement(_)
            | UiNodeKindOf::InheritedInput(_)
            | UiNodeKindOf::Value(_)
            | UiNodeKindOf::TableOfParticles(_) => {}
        }
    }

    /// The name a user knows it by, `entry_name` naming the project's entries: the scene or rule
    /// it places, or what it declares.
    pub fn name(&self, entry_name: impl Fn(SceneId) -> String) -> String {
        match self {
            UiNodeKindOf::Placement(placement) => match placement.placed() {
                Placed::Scene(entry, _) | Placed::Rule(entry) => entry_name(*entry),
                Placed::Inline(inline) => inline.name(),
            },
            UiNodeKindOf::TableOfParticles(table) => table.table_use.name().to_owned(),
            UiNodeKindOf::Input(input) => input.label.clone(),
            UiNodeKindOf::InheritedInput(input) => inherited_input_name(&input.role),
            UiNodeKindOf::Output(output) => output.label.clone(),
            UiNodeKindOf::Value(value) => value.label.clone(),
        }
    }
}

impl<A> UiNodeKind<A> {
    /// What of it its graph compiles to, for one session, but the values set on a placement's
    /// inputs, which their holder hashes: a change recompiles the graph. All of it but what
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
    /// recompiles. Never the values set on a placement's inputs.
    pub(crate) fn hash_split(
        &self,
        own_value: Option<&Value>,
        compiled: &mut impl Hasher,
        interface_only: &mut impl Hasher,
    ) {
        std::mem::discriminant(self).hash(compiled);
        match self {
            UiNodeKindOf::Placement(placement) => placement.hash_compiled(compiled),
            UiNodeKindOf::TableOfParticles(table) => table.hash(compiled),
            UiNodeKindOf::InheritedInput(input) => input.hash(compiled),
            // The part it plays is only its slot's role in the interface.
            UiNodeKindOf::Output(OutputDeclaration {
                id,
                label,
                slot_type,
                archetype_part,
            }) => {
                (id, label, slot_type).hash(compiled);
                archetype_part.hash(interface_only);
            }
            UiNodeKindOf::Input(InputDeclaration {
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
            UiNodeKindOf::Value(ValueDeclaration {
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

impl InputDeclaration {
    /// Its pins: its one output pin, and the input no wire feeds of an Input of a value, its
    /// default ([`VALUE_INPUT`]), or of an image, the function it gives shown on its own
    /// ([`DEFAULT_FUNCTION_INPUT`]) - the one standing in for its graph's input, nested in it.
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
    /// interface declares, placing the same function standing in for it, fed only by the
    /// placement nested in it.
    fn default_function_slot(&self) -> Result<InputSlot> {
        let mut slot = self.slot_of(default_function_input(), "Default")?;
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
    ValueKey::AuthoredValue {
        scene,
        of: node.as_authored(),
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
    pub kind: StoredKind,
    /// Whether the menu offers it. One it does not is still placed by its id,
    /// and opens where a project placed it.
    pub listed: bool,
    /// What the menu says of it, and the words its search finds it by.
    pub metadata: EntryMetadata,
}

impl IntrinsicUiNodeEntry {
    /// Listed, with no metadata.
    fn new(id: impl Into<String>, name: impl Into<String>, kind: StoredKind) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            kind,
            listed: true,
            metadata: EntryMetadata::default(),
        }
    }

    fn with_metadata(self, metadata: EntryMetadata) -> Self {
        Self { metadata, ..self }
    }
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
        .map(|(value_type, slot_type)| {
            IntrinsicUiNodeEntry::new(
                format!("value.{}", value_type.id()),
                value_type.label(),
                StoredKind::Value(ValueDeclaration {
                    label: value_type.label().to_owned(),
                    slot_type: slot_type.clone(),
                    editing_spec: EditingSpec::default(),
                }),
            )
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
        entries.push(IntrinsicUiNodeEntry::new(
            format!("input.{id}"),
            format!("{label} Input"),
            StoredKind::Input(InputDeclaration {
                id: SlotId::normalized_from(label),
                label: label.to_owned(),
                slot_type,
                editing_spec: EditingSpec::default(),
                archetype_part: None,
            }),
        ));
    }
    for role in [
        InheritedRole::Clock(ClockRole::CurrentTime),
        InheritedRole::CurrentDate,
        InheritedRole::render_size(),
        InheritedRole::RenderAspectRatio,
    ] {
        entries.push(IntrinsicUiNodeEntry::new(
            format!("input.{}", role.slot_id()),
            inherited_input_name(&role),
            StoredKind::InheritedInput(InheritedInputDeclaration { role }),
        ));
    }
    let outputs = values
        .iter()
        .map(|(value_type, slot_type)| (Some(*value_type), slot_type.clone()))
        .chain(std::iter::once((None, SlotType::RADIANCE_IMAGE)));
    for (value_type, slot_type) in outputs {
        let (id, label) = type_id_and_label(value_type);
        entries.push(IntrinsicUiNodeEntry::new(
            format!("output.{id}"),
            format!("{label} Output"),
            StoredKind::Output(OutputDeclaration {
                id: SlotId::normalized_from(label),
                label: label.to_owned(),
                slot_type,
                archetype_part: None,
            }),
        ));
    }
    entries.push(IntrinsicUiNodeEntry::new(
        "math.expression",
        "Math Expression",
        StoredKind::expression(ExpressionDeclaration::new("a + b", ValueType::Number)),
    ));
    entries.push(
        IntrinsicUiNodeEntry::new(
            "audio.levels",
            "Audio Levels",
            StoredKind::audio_levels(AudioBands::default()),
        )
        .with_metadata(EntryMetadata {
            keywords: ["bass", "kick", "beat", "volume", "loudness", "band", "frequency", "fft"]
                .map(str::to_owned)
                .into(),
            description: Some(
                "Each band from 0, at the floor, to 1, at full scale. Tip: drag its bands over the spectrum in the Inspector.".to_owned(),
            ),
            ..EntryMetadata::default()
        }),
    );
    for table_use in TableUse::iter() {
        let id = match table_use {
            TableUse::Population => "particles.from_table",
            TableUse::Spawner => "particles.spawn_from_table",
        };
        entries.push(IntrinsicUiNodeEntry {
            // Spawn from Table is unlisted: spawning every row at every frame, it grows a pool
            // without bound under a Table of an image's pixels. Spawn from Image is the spawner
            // to place (`353-On First Frame.md`).
            // TODO(Particles) a listed Table spawner again, spawning its rows once each or on an
            // event (`Particle.md`), for a deaths Table's fireworks.
            listed: table_use != TableUse::Spawner,
            ..IntrinsicUiNodeEntry::new(id, table_use.name(), table_use.kind())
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

#[expect(clippy::unwrap_used, reason = "a constant following the id convention")]
pub fn default_function_input() -> SlotId {
    SlotId::new(DEFAULT_FUNCTION_INPUT).unwrap()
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

    /// The UiNode the menu's entry `id` places.
    fn placed(id: &str) -> UiNodeKind {
        let entry = intrinsic_ui_node_entry(id).unwrap();
        (entry.kind.clone()).into_kind(ScenePlacementId::new(0, 1), &entry.name, BTreeMap::new())
    }

    /// A placing kind is written in the shape older builds read, and read back from it: the
    /// `placed_as` a rule could be stored with included.
    #[test]
    fn a_placing_kind_keeps_the_shape_older_builds_read() {
        let scene = SceneId::from_raw(7);
        let written = |kind: &StoredKind| serde_json::to_value(kind).unwrap();
        let read = |json: serde_json::Value| serde_json::from_value::<StoredKind>(json).unwrap();
        for (kind, key) in [
            (StoredKind::placing_scene(scene), "Scene"),
            (StoredKind::placing_pack(scene), "Scene"),
            (StoredKind::placing_rule(scene), "Rule"),
        ] {
            let json = written(&kind);
            assert!(json.get(key).is_some(), "{json}");
            assert_eq!(read(json), kind);
        }
        let scene_json = written(&StoredKind::placing_scene(scene))["Scene"]["scene"].clone();
        let rule_as_scene =
            serde_json::json!({"Scene": {"scene": scene_json, "placed_as": "rule"}});
        assert_eq!(read(rule_as_scene), StoredKind::placing_rule(scene));
    }

    /// Each UiNode the menu offers has its pins, an id and a name of its
    /// own: a value type the graph format cannot declare is not offered.
    #[test]
    fn each_intrinsic_ui_node_entry_has_its_pins_and_an_id_and_a_name_of_its_own() {
        let entries = intrinsic_ui_node_entries();
        for entry in entries {
            let kind: UiNodeKind =
                (entry.kind.clone()).into_kind(ScenePlacementId::new(0, 1), "", BTreeMap::new());
            let interface = kind.own_interface().unwrap();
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
        let value = placed("value.number");
        let input = placed("input.number");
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
            let interface = placed(id).own_interface().unwrap().unwrap();
            interface.input(VALUE_INPUT).map(|slot| {
                let has_default = slot.fields(Dimension::Two).default.is_some();
                (slot.contract.feeding.takes_a_wire(), has_default)
            })
        };
        assert_eq!(held("value.number"), Some((false, true)));
        assert_eq!(held("input.number"), Some((false, true)));
        assert_eq!(held("input.image"), None);
        let image = placed("input.image");
        assert!(image.to_local_value().is_none());
    }
}
