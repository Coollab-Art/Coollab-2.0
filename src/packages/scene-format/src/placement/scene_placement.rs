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
use slots::prelude::{FrequencyValue, ValueRef, hash_value};
use slots::{Binding, BoundTypes, Interface, ReadAsFunction, ResolutionScale, SlotId, SlotPath};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use utils::{Error, Result, ResultExt, stable_hash};

runtime::authored_id_type!(
    /// Identifies a placement of a scene across every edit: what the values left on its inputs
    /// are keyed by in its host's value store, and what its state and its errors are kept under.
    ScenePlacementId
);

/// What a placement places: a scene its host lists, or one only it holds, made from what the
/// user typed on it (a Math Expression's code), of its format `I`.
#[derive(Clone, Debug, PartialEq, Hash)]
pub enum Placed<I> {
    Scene(SceneId),
    Inline(I),
}

/// The source of a scene only its placement holds.
pub trait InlineSource {
    /// The scene it makes, identified as `id`.
    fn scene(&self, id: SceneId) -> Result<Scene>;
}

/// A scene placed somewhere - on a canvas, by a UiNode - with what is set on it. Its format knows
/// nothing of its host but the values `A` it sets on its inputs: what it compiles (the format's
/// lowering), or all the user set (the editor's document).
#[derive(Clone, Debug, PartialEq)]
pub struct ScenePlacement<I, A> {
    pub id: ScenePlacementId,
    /// What errors and profiles call it. Display only: two placements may share one.
    pub label: String,
    pub placed: Placed<I>,
    pub values: A,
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
    pub nested: BTreeMap<SlotId, NestedPlacement<I, A>>,
}

/// A placement nested in an input of another ([`ScenePlacement::nested`]).
#[derive(Clone, Debug, PartialEq)]
pub struct NestedPlacement<I, A> {
    /// Its output feeding the input.
    pub output: SlotId,
    pub placement: ScenePlacement<I, A>,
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
    /// member composes every Bundle above it, split or not.
    pub split: &'a BTreeSet<SlotPath>,
    pub implicit: Option<ImplicitInput<'a>>,
    pub binding: &'a Binding,
    pub bound: &'a BoundSlots,
}

impl<I, A> ScenePlacement<I, A> {
    /// `placed`, labelled `label`, as placed: stepped every frame, nothing set on it but
    /// `values`.
    pub fn new(
        id: ScenePlacementId,
        label: impl Into<String>,
        placed: Placed<I>,
        values: A,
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
            Placed::Scene(scene) => *scene,
            Placed::Inline(_) => SceneId::from_raw(stable_hash(&format!("inline {}", self.id))),
        }
    }

    /// The same placement, each placement in it setting the values `values` makes of what it
    /// sets now.
    pub fn with_values<B>(&self, values: &impl Fn(&Self) -> B) -> ScenePlacement<I, B>
    where
        I: Clone,
    {
        ScenePlacement {
            id: self.id,
            label: self.label.clone(),
            placed: self.placed.clone(),
            values: values(self),
            values_set_by_owner: self.values_set_by_owner.clone(),
            quality: self.quality,
            update_rate: self.update_rate.clone(),
            nested: (self.nested.iter())
                .map(|(input, nested)| {
                    let placement = nested.placement.with_values(values);
                    let output = nested.output.clone();
                    (input.clone(), NestedPlacement { output, placement })
                })
                .collect(),
        }
    }

    /// Feeds `compiled` what of it its host compiles to: all but its values, and those of the
    /// placements nested in it, which their holder hashes.
    pub fn hash_compiled(&self, compiled: &mut impl Hasher)
    where
        I: Hash,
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
            (input, &nested.output).hash(compiled);
            nested.placement.hash_compiled(compiled);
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
        let bound_types = &arrivals.binding.bound_types;
        let wiring = self.wiring(at, interface, bound_types, arrivals.wired, arrivals.split);
        // Its own scale times its host's: what it places renders at that fraction of the render
        // size, but only its own scale stores its outputs - what its host's alone shrinks, the
        // host stores, so a scene at 50% does not bake between every placement.
        let scale = self.quality.resolution_scale;
        let render_size = if scale.is_one() {
            at.render_size
        } else {
            let within_the_host = (scale.within(at.host_scale))
                .with_context(|| format!("the resolution scale of '{}'", self.label))?;
            scaled_render_size(graph, within_the_host)
        };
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
        let outputs = match render_size {
            Some(size) if !scale.is_one() => outputs_stored_at(graph, &outputs, size)?,
            Some(_) | None => outputs,
        };
        Ok((outputs, warnings))
    }

    /// Its scene `scene` into `graph` as `function`, bound as `bound`: its inputs other than the
    /// function's arguments wired as `wired` wires them, the others reading what is set on them.
    pub fn place_as_function(
        &self,
        graph: &mut HirGraph,
        scene: &Scene,
        host_scene: SceneId,
        (wired, split, bound): (&BTreeMap<SlotPath, Wire>, &BTreeSet<SlotPath>, &BoundSlots),
        function: &ReadAsFunction,
    ) -> Result<OutputPin<TypedAtConstruction>> {
        let interface = scene.interface().ready_or_error()?;
        let arguments = &function.arguments;
        let mut function = scene.place_as_function(&self.label, bound, function)?;
        // What is wired into its arguments is their default, never read: a reader passes them.
        let parameters: BTreeMap<SlotPath, Wire> = (wired.iter())
            .filter(|(path, _)| !arguments.contains(&path.slot))
            .map(|(path, wire)| (path.clone(), wire.clone()))
            .collect();
        let at = PlacingIn {
            host_scene,
            enclosing: &[],
            render_size: None,
            host_scale: ResolutionScale::default(),
        };
        let wiring = self.wiring(&at, interface, &bound.types, &parameters, split);
        connect_and_plug(graph, &mut function, &wiring)?;
        graph.add_node(function).output_pin()
    }

    fn wiring<'w>(
        &'w self,
        at: &PlacingIn,
        interface: &'w Interface,
        bound_types: &'w BoundTypes,
        wired: &'w BTreeMap<SlotPath, Wire>,
        split: &BTreeSet<SlotPath>,
    ) -> PlacementWiring<'w> {
        PlacementWiring::new(
            (at.host_scene, self.id.as_authored()),
            &self.values_set_by_owner,
            interface,
            bound_types,
            wired,
            split,
        )
    }
}

impl<I: InlineSource, A> ScenePlacement<I, A> {
    /// The scene it places: `scenes`' own, or the one it holds.
    pub fn scene<'s>(&self, scenes: &'s Scenes) -> Result<Cow<'s, Scene>> {
        match &self.placed {
            Placed::Scene(scene) => Ok(Cow::Borrowed(scenes.get(*scene)?)),
            Placed::Inline(source) => Ok(Cow::Owned(source.scene(self.scene_id())?)),
        }
    }
}
