use super::place::{outputs_stored_at, plug_render_size, scaled_render_size};
use super::wiring::{PlacementWiring, Wire, connect_and_plug};
use super::{ImplicitInput, QualityTrade};
use crate::{Scene, Scenes};
use compiler::BoundSlots;
use compiler::hir_graph::HirGraph;
use compiler::ir::{HirConstant, UpdateRate};
use compiler::pin::{InputPinGroup, OutputPin, OutputPins, TypedAtConstruction};
use runtime::operations::prelude::DtyImageSize;
use runtime::{AuthoredId, SceneId, UiNodePath};
use slots::prelude::{FrequencyValue, Value, ValueRef, hash_value};
use slots::{Interface, ReadAsFunction, ResolutionScale, SlotId, SlotPath};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use utils::{Error, Result, ResultExt, stable_hash};

runtime::authored_id_type!(
    /// Identifies a placement of a scene across every edit: what the values left on its inputs
    /// are keyed by in its host's value store, and what its state and its errors are kept under.
    ScenePlacementId
);

/// What a placement places, and as what: a scene its host lists, a rule, or a scene only it holds,
/// made from what the user typed on it (a Math Expression's code), of its format `Inline`. Each carries
/// only the modes it may be placed in.
#[derive(Clone, Debug, PartialEq, Hash)]
pub enum Placed<Inline> {
    /// A scene its host lists, run as `PlacedAs` says.
    Scene(SceneId, PlacedAs),
    /// A particle rule, by its host's entry holding it, which a particle scene compiles into its
    /// system: no scene is called.
    Rule(SceneId),
    Inline(Inline),
}

/// What a placement of a scene its host lists makes of it, which the user picks by the nodes
/// menu's tab they place it from, and switches in the Inspector: a particle scene runs as a scene
/// of its own anywhere, or joins a particle scene's system as a pack.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlacedAs {
    /// Run as a scene, its outputs its own: a particle scene steps a system of its own, its
    /// image an Image Generator's.
    Scene,
    /// A particle scene inlined into the system of the particle scene holding it, which only one
    /// of the same dimension may.
    Pack,
}

impl<Inline> Placed<Inline> {
    /// The scene it runs, as a scene or a pack; `None` for a rule, and a scene only it holds.
    pub fn scene(&self) -> Option<SceneId> {
        match self {
            Placed::Scene(scene, _) => Some(*scene),
            Placed::Rule(_) | Placed::Inline(_) => None,
        }
    }

    /// The rule it places; `None` for a scene.
    pub fn rule(&self) -> Option<SceneId> {
        match self {
            Placed::Rule(entry) => Some(*entry),
            Placed::Scene(..) | Placed::Inline(_) => None,
        }
    }

    /// The entry of its host it places: the scene it runs, or its rule's. `None` for a scene
    /// only it holds.
    pub fn placed_entry(&self) -> Option<SceneId> {
        match self {
            Placed::Scene(entry, _) | Placed::Rule(entry) => Some(*entry),
            Placed::Inline(_) => None,
        }
    }

    /// The scene only it holds; `None` for one of its host's.
    pub fn inline(&self) -> Option<&Inline> {
        match self {
            Placed::Inline(inline) => Some(inline),
            Placed::Scene(..) | Placed::Rule(_) => None,
        }
    }

    /// As [`Self::inline`], to edit.
    pub fn inline_mut(&mut self) -> Option<&mut Inline> {
        match self {
            Placed::Inline(inline) => Some(inline),
            Placed::Scene(..) | Placed::Rule(_) => None,
        }
    }

    /// Whether a scene is called for it: one of its host's, or one only it holds - never for a
    /// rule, which its particle scene compiles into its system.
    pub fn calls_a_scene(&self) -> bool {
        match self {
            Placed::Scene(..) | Placed::Inline(_) => true,
            Placed::Rule(_) => false,
        }
    }

    /// The same, placing the entries `rename` maps its own to: what moving it to another project
    /// does, where the entries have other ids.
    pub fn renamed(&mut self, rename: impl Fn(SceneId) -> SceneId) {
        match self {
            Placed::Scene(entry, _) | Placed::Rule(entry) => *entry = rename(*entry),
            Placed::Inline(_) => {}
        }
    }
}

/// The source of a scene only its placement holds.
pub trait InlineSource {
    /// The scene it makes, identified as `id`.
    fn scene(&self, id: SceneId) -> Result<Scene>;
}

/// A scene placed somewhere - on a canvas, by a UiNode - with what is set on it. Its format knows
/// nothing of its host but the values `Values` it sets on its inputs: what it compiles (the format's
/// lowering), or all the user set (the editor's document).
#[derive(Clone, Debug, PartialEq)]
pub struct ScenePlacement<Inline, Values> {
    pub id: ScenePlacementId,
    /// What errors and profiles call it. Display only: two placements may share one.
    pub label: String,
    pub placed: Placed<Inline>,
    pub values: Values,
    /// The values its owner's default function sets on its inputs
    /// ([`slots::DefaultInput::Value`]): what an input left unwired reads until edited, in place
    /// of its scene's default.
    pub values_set_by_owner: BTreeMap<SlotId, serde_json::Value>,
    pub quality: QualityTrade,
    /// How often it steps its scene, and at what rate: a constant, which placing it wires into its
    /// call's rate pin.
    // TODO(Time) once the rate has its UI, make it a value of the call set from the placement's
    // inspector instead of a constant; the editor sets none yet.
    pub update_rate: UpdateRate<FrequencyValue>,
    /// The placements nested in its inputs, by input: the function placed into each, its default
    /// or one the user picked, which it places as what feeds that input.
    pub nested: BTreeMap<SlotId, NestedPlacement<Inline, Values>>,
}

/// A placement nested in an input of another ([`ScenePlacement::nested`]). Which of its outputs
/// feeds the input, its format derives from the input and the scene's interface.
#[derive(Clone, Debug, PartialEq)]
pub struct NestedPlacement<Inline, Values> {
    /// The output the user wired it from into the input, before nesting it there: read only
    /// where the format cannot tell which output feeds the input, its scene having several that
    /// fit it. `None` for a default, or a scene picked for the input.
    pub chosen_output: Option<SlotId>,
    pub placement: ScenePlacement<Inline, Values>,
}

/// Where a placement is placed.
pub struct PlacingIn<'a> {
    /// The authored scene holding it, which keys what its inputs left unwired read.
    pub host_scene: SceneId,
    /// The packs inlining its host into the scene compiled, the outermost first: its call is
    /// sited under them ([`UiNodePath::enclosing`]).
    pub enclosing: &'a [AuthoredId],
    /// The render size of its host, where that is not the graph's.
    pub render_size: Option<OutputPin<DtyImageSize>>,
    /// The resolution scale of its host.
    pub host_scale: ResolutionScale,
}

/// What arrives at the inputs of a placement.
pub struct Arrivals<'a> {
    pub wired: &'a BTreeMap<SlotPath, Wire>,
    /// The Bundle inputs, and members of them, split into their members' pins: a wire into a
    /// member composes every Bundle above it, split or not. `None` for a placement nested in an
    /// input, which no wire goes into.
    pub split: Option<&'a BTreeSet<SlotPath>>,
    pub implicit: Option<ImplicitInput<'a>>,
    /// What its scene is bound to, its types included.
    pub bound: &'a BoundSlots,
}

impl<Inline, Values> ScenePlacement<Inline, Values> {
    /// `placed`, labelled `label`, as placed: stepped every frame, nothing set on it but
    /// `values`.
    pub fn new(
        id: ScenePlacementId,
        label: impl Into<String>,
        placed: Placed<Inline>,
        values: Values,
    ) -> Self {
        Self {
            id,
            label: label.into(),
            placed,
            values,
            values_set_by_owner: BTreeMap::new(),
            quality: QualityTrade::default(),
            update_rate: UpdateRate::EveryFrame,
            nested: BTreeMap::new(),
        }
    }

    /// It, then the placements nested in it, at any depth, each before those nested in it.
    pub fn placements(&self) -> Vec<&Self> {
        let mut placements = vec![self];
        for nested in self.nested.values() {
            placements.extend(nested.placement.placements());
        }
        placements
    }

    /// The placement `id`: it, or one nested in it at any depth, to edit.
    pub fn placement_mut(&mut self, id: ScenePlacementId) -> Option<&mut Self> {
        if self.id == id {
            return Some(self);
        }
        (self.nested.values_mut()).find_map(|nested| nested.placement.placement_mut(id))
    }

    /// The id of the scene it places: one only it holds is identified by its own id.
    pub fn scene_id(&self) -> SceneId {
        match &self.placed {
            Placed::Scene(entry, _) | Placed::Rule(entry) => *entry,
            Placed::Inline(_) => SceneId::from_raw(stable_hash(&format!("inline {}", self.id))),
        }
    }

    /// The same placement setting `values`, and nesting nothing: each placement nested in it sets
    /// values of its own, which its holder nests with them.
    pub fn with_values<NewValues>(&self, values: NewValues) -> ScenePlacement<Inline, NewValues>
    where
        Inline: Clone,
    {
        ScenePlacement {
            id: self.id,
            label: self.label.clone(),
            placed: self.placed.clone(),
            values,
            values_set_by_owner: self.values_set_by_owner.clone(),
            quality: self.quality,
            update_rate: self.update_rate.clone(),
            nested: BTreeMap::new(),
        }
    }

    /// Feeds `compiled` what of it its host compiles to: all but its values, and those of the
    /// placements nested in it, which their holder hashes.
    pub fn hash_compiled(&self, compiled: &mut impl Hasher)
    where
        Inline: Hash,
    {
        let ScenePlacement {
            id,
            label,
            placed,
            values: _,
            values_set_by_owner,
            quality,
            update_rate,
            nested,
        } = self;
        (id, label, placed, values_set_by_owner, quality).hash(compiled);
        update_rate.map(|_| ()).hash(compiled);
        if let Some(rate) = update_rate.rate() {
            hash_value(ValueRef::Frequency(rate), compiled);
        }
        nested.len().hash(compiled);
        for (input, nested) in nested {
            (input, &nested.chosen_output).hash(compiled);
            nested.placement.hash_compiled(compiled);
        }
    }

    /// Feeds `compiled` all of it: [`Self::hash_compiled`] then [`Self::hash_values`], for a holder
    /// whose compiled code depends on every value set on it.
    pub fn hash_whole<'v>(&'v self, compiled: &mut impl Hasher)
    where
        Inline: Hash,
        &'v Values: IntoIterator<Item = (&'v SlotId, &'v Value)>,
    {
        self.hash_compiled(compiled);
        self.hash_values(compiled);
    }

    /// Feeds `compiled` the id and the values of it and of every placement nested in it: what its
    /// holder adds to [`Self::hash_compiled`] where those values compile.
    pub fn hash_values<'v>(&'v self, compiled: &mut impl Hasher)
    where
        &'v Values: IntoIterator<Item = (&'v SlotId, &'v Value)>,
    {
        for placement in self.placements() {
            placement.id.hash(compiled);
            for (slot, value) in &placement.values {
                slot.hash(compiled);
                hash_value(value, compiled);
            }
        }
    }

    /// Its call into `graph`, placing `scene` of `interface`: its inputs wired as `arrivals` says,
    /// the others reading what is set on them, its call sited at its path in `at`. What it gives,
    /// and its scene's interface warnings.
    pub fn place(
        &self,
        graph: &mut HirGraph,
        scene: &Scene,
        at: &PlacingIn,
        arrivals: Arrivals,
    ) -> Result<(OutputPins, Vec<Error>)> {
        let interface = scene.interface().ready_or_error()?;
        let update_rate =
            (self.update_rate).map(|rate| graph.add_node(HirConstant::new(rate.clone())));
        let (mut call, mut warnings) = scene.place(&self.label, arrivals.bound, update_rate)?;
        let wiring = self.wiring(at, interface, &arrivals);
        let render_size = self.render_size(graph, at)?;
        if let Some(size) = render_size {
            plug_render_size(&mut call, size)?;
        }
        call.call_site = Some(UiNodePath::inside(at.enclosing, self.id.as_authored()));
        call.bake_setting = self.quality.bake_setting;
        if let Some(implicit) = arrivals.implicit {
            call.input_pin(implicit.id.as_str())?
                .connect(implicit.producer)?;
        }
        warnings.extend(connect_and_plug(graph, &mut call, &wiring)?);
        let outputs = graph.add_node(call);
        // Only its own scale stores its outputs: what its host's alone shrinks, the host stores,
        // so a scene at 50% does not bake between every placement.
        let outputs = match render_size {
            Some(size) if !self.quality.resolution_scale.is_one() => {
                outputs_stored_at(graph, &outputs, size)?
            }
            Some(_) | None => outputs,
        };
        Ok((outputs, warnings))
    }

    /// Its scene `scene` into `graph` as `function`, at `at`: its inputs other than the function's
    /// arguments wired as `arrivals` says, the others reading what is set on them, rendering at
    /// the size its value would. Its call is sited nowhere: a placement read as a value and as
    /// functions places a call each, which one site would give one state.
    pub fn place_as_function(
        &self,
        graph: &mut HirGraph,
        scene: &Scene,
        at: &PlacingIn,
        arrivals: Arrivals,
        function: &ReadAsFunction,
    ) -> Result<OutputPin<TypedAtConstruction>> {
        let interface = scene.interface().ready_or_error()?;
        let arguments = &function.arguments;
        let mut function = scene.place_as_function(&self.label, arrivals.bound, function)?;
        // What is wired into its arguments is their default, never read: a reader passes them.
        let parameters: BTreeMap<SlotPath, Wire> = (arrivals.wired.iter())
            .filter(|(path, _)| !arguments.contains(&path.slot))
            .map(|(path, wire)| (path.clone(), wire.clone()))
            .collect();
        let wiring = self.wiring(
            at,
            interface,
            &Arrivals {
                wired: &parameters,
                ..arrivals
            },
        );
        if let Some(size) = self.render_size(graph, at)? {
            plug_render_size(&mut function, size)?;
        }
        connect_and_plug(graph, &mut function, &wiring)?;
        graph.add_node(function).output_pin()
    }

    /// The size what it places renders at, `None` for the graph's: its own resolution scale
    /// times its host's.
    fn render_size(
        &self,
        graph: &mut HirGraph,
        at: &PlacingIn,
    ) -> Result<Option<OutputPin<DtyImageSize>>> {
        let scale = self.quality.resolution_scale;
        if scale.is_one() {
            return Ok(at.render_size);
        }
        let within_the_host = (scale.within(at.host_scale))
            .with_context(|| format!("the resolution scale of '{}'", self.label))?;
        Ok(scaled_render_size(graph, within_the_host))
    }

    fn wiring<'w>(
        &'w self,
        at: &PlacingIn,
        interface: &'w Interface,
        arrivals: &Arrivals<'w>,
    ) -> PlacementWiring<'w> {
        PlacementWiring::new(
            (at.host_scene, self.id.as_authored()),
            &self.values_set_by_owner,
            interface,
            &arrivals.bound.types,
            arrivals.wired,
            arrivals.split,
        )
    }
}

impl<Inline: InlineSource, Values> ScenePlacement<Inline, Values> {
    /// The scene it places: `scenes`' own, or the one it holds.
    pub fn scene<'s>(&self, scenes: &'s Scenes) -> Result<Cow<'s, Scene>> {
        match &self.placed {
            Placed::Scene(entry, _) | Placed::Rule(entry) => Ok(Cow::Borrowed(scenes.get(*entry)?)),
            Placed::Inline(source) => Ok(Cow::Owned(source.scene(self.scene_id())?)),
        }
    }
}
