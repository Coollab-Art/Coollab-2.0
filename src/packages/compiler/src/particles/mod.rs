//! Particle systems: rules - the outputs of a Brick playing simulation roles
//! (`slots::SimulationRole`), each a WGSL function over one particle whose parameters read it and
//! whose returned members write it by role - reflected and analysed here, planned into a system
//! (`plan_particle_system`) whose kernels are composed from them, run by [`HirParticleSystem`] - a
//! fixed population, one particle per row of a Table, or a pool its spawners give birth to
//! (`pool.rs`), its neighbour rules reading each other through the grids it builds each step
//! (`grid.rs`) - and drawn by [`HirParticleSprites`]. The compiler never sees a Brick file: a
//! format reads one into a [`ParticleRuleSource`]. See `274-Particle Rule Files.md`.

mod bindings;
mod derived;
mod dimension;
mod drawn;
mod filter;
mod generated;
mod grid;
mod kernels;
mod pool;
mod reflect;
mod roles;
mod shape;
mod sprites;
mod system;
mod system_plan;
mod taint;
#[cfg(test)]
mod tests;

#[cfg(test)]
use runtime::{NodeId, UiNodePath};

pub use derived::{Derived, SizePart};
pub use dimension::{Dimension, PerDimension, aliases_wgsl};
use dimension::{rotation_encoding, vec_encoding};
pub use filter::{ParticleFilter, is_filtered};
pub use generated::{RuleInputKind, rule_built_ins_outside_a_system_wgsl};
pub use reflect::{
    CustomAttribute, Field, NeighborReach, NeighborSum, Neighbors, ReflectedRule, Stage,
    StageMember, StageOutput, StageParameter, compile_time_toggle, drive_toggle, drive_toggle_id,
    reflect_rule, toggle_is_off,
};
pub use roles::{
    AtBirth, attribute_encoding_of, attribute_wgsl_type, force_encoding, role_at_birth,
    role_code_encoding, role_default_wgsl, role_encoding,
};
pub use shape::{DtyParticleShape, ParticleShape};
pub use sprites::{DtySpriteShape, HirParticleSprites, SpriteShape};
pub use system::{
    ColumnOverride, HirParticleSystem, MinRateFrom, ParticlePopulation, ParticleRuleInstance,
    ParticleSources, ParticleTableSpawner, highest_min_rate,
};
pub use system_plan::{
    Attribute, AttributeKey, Birth, Composition, Conflict, ConflictAt, GridKind, GridPlan, Mode,
    ParticleSystemPlan, PerGrid, Population, RuleInstance, SpawnSource, Storage, SystemSource,
    TableSpawner, Writer, find_conflicts, plan_particle_system,
};

use crate::hir_graph::HirGraph;
use crate::ir::{HirConstant, HirCountFromInteger};
use crate::pin::OutputPin;
use crate::wgsl_composer::SharedModuleResolver;
use runtime::operations::prelude::DtyCount;
use slots::prelude::{FrequencyValue, IntegerValue};
use slots::{DeclaredValueType, Encoding, InputSlot, SimulationFunction, SimulationRole, SlotId};
use std::num::NonZeroU32;
use utils::{Result, unsupported_error, user_error};

/// A particle rule as its format read it: a Brick whose outputs play simulation roles.
#[derive(Clone, Debug)]
pub struct ParticleRuleSource {
    /// Its output functions and helpers. Whatever lines it starts on are the lines naga's errors
    /// name, so a format pads it to the lines of its file.
    pub wgsl: String,
    /// The inputs its author declares, in order, as each dimension reads them: they differ only
    /// in the ValueType of an input whose type follows the dimension (a direction, a vector).
    pub inputs: PerDimension<Vec<InputSlot>>,
    /// Its custom attributes.
    pub attributes: Vec<DeclaredAttribute>,
    /// Its outputs playing simulation roles, the others left out.
    pub outputs: Vec<RuleOutput>,
    /// What its code's imports resolve through: its holder's.
    pub modules: SharedModuleResolver,
}

/// An output of a Brick playing a simulation role.
#[derive(Clone, Debug)]
pub struct RuleOutput {
    /// The name of its WGSL function.
    pub id: SlotId,
    pub role: SimulationRole,
    pub function: SimulationFunction,
    /// The rate below which it misbehaves (a collider tunnelled through, a stiff spring
    /// exploding): a system steps at least this often.
    pub min_rate: Option<FrequencyValue>,
    /// A `constraint`'s; `None` for any other role, and a constraint of the default options.
    pub constraint: Option<ConstraintOptions>,
    /// The neighbours an `interact` reads; `None` for any other role.
    pub needs: Option<Need>,
}

/// What a `constraint` declares of itself.
#[derive(Clone, Debug, Default)]
pub struct ConstraintOptions {
    /// It must hold at the end of a step (a wrap, a bound): it runs after the soft ones.
    pub hard: bool,
    /// How many times a step runs the constraints of a system holding it, for physics converging
    /// only over several passes (a pile of colliding particles): the system takes the highest
    /// any of its rules asks.
    pub iterations: Option<NonZeroU32>,
}

/// The most [`ConstraintOptions::iterations`] a rule may ask: each is a pass over the particles
/// in every step of a system reading neighbours in its constraints, a pass of its own in the
/// compiled graph, which this bounds the growth of (`300-Particle Constraints and Collision.md`).
pub const MAX_ITERATIONS: u32 = 16;

/// A structure a rule reads besides its own particle, which its system builds each step and
/// shares between the rules needing it.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(
    test,
    derive(serde::Deserialize),
    serde(rename_all = "snake_case", deny_unknown_fields)
)]
pub enum Need {
    /// The other particles within `reach`, each of which its `interact` stage is called with,
    /// the results summed.
    Neighbors { reach: NeighborReach },
}

/// A custom attribute, as its Brick declares it in its `attributes`.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(test, derive(serde::Deserialize), serde(deny_unknown_fields))]
pub struct DeclaredAttribute {
    pub id: SlotId,
    #[cfg_attr(test, serde(rename = "type"))]
    pub value_type: DeclaredValueType,
    /// Also a column of the system's output Table, `<instance>.<id>`.
    #[cfg_attr(test, serde(default))]
    pub public: bool,
}

impl DeclaredAttribute {
    /// The encoding a particle stores it in, in `dimension`: its ValueType's 32-bit one, of no
    /// choice - a custom attribute holds numbers.
    pub fn encoding(&self, dimension: Dimension) -> Result<Encoding> {
        let id = &self.id;
        let value_type = self.value_type.in_dimension(dimension);
        let holding_numbers = || "declare it a `Number`, a `Vector` or an `Integer`";
        // TODO(Particles) a custom attribute of a ValueType with an encoding choice (a colour, an
        // angle), once a declaration says its encoding beside its type.
        if value_type.has_encoding_choice() {
            return Err(unsupported_error!(
                "the attribute `{id}` of type {value_type:?}: a custom attribute holds numbers"
            )
            .fix(holding_numbers()));
        }
        (Encoding::of_shader_value(value_type))
            .filter(|encoding| attribute_wgsl_type(*encoding).is_ok())
            .ok_or_else(|| {
                user_error!(
                    "the attribute `{id}` is a {value_type:?}, which a particle cannot hold"
                )
                .fix(holding_numbers())
            })
    }
}

/// A count of `value`, for a pin taking a count Data rather than an integer (a pass's binding):
/// 0 for what a kernel appends through.
fn constant_count(graph: &mut HirGraph, value: i64) -> OutputPin<DtyCount> {
    let mut count = HirCountFromInteger::new("a particle system's count");
    count
        .integer
        .connect(graph.add_node(HirConstant::new(IntegerValue(value))));
    graph.add_node(count)
}

/// The path of the UiNode `NodeId::new(site, counter)` of the scene compiled.
#[cfg(test)]
pub(crate) fn ui_node_path(site: u64, counter: u64) -> UiNodePath {
    UiNodePath::of_ui_node(NodeId::new(site, counter))
}

/// A Number input `radius`, as a Brick declares it: the radius of a neighbour rule reading its
/// neighbours within it (`ParticleRuleSource::read_neighbors_within_radius`).
#[cfg(test)]
pub(crate) const RADIUS_INPUT: &str = r#"{"id": "radius", "type": "Number", "default": 0.1}"#;

/// The inputs of a rule declaring [`RADIUS_INPUT`] alone.
#[cfg(test)]
pub(crate) fn radius_inputs() -> PerDimension<Vec<InputSlot>> {
    let declared: Vec<slots::DeclaredInput> =
        serde_json::from_str(&format!("[{RADIUS_INPUT}]")).unwrap();
    PerDimension::same(slots::declared_input_slots(&declared).unwrap())
}

/// A test rule: its WGSL, and its declaration - its `attributes` and its `outputs` - in the shape
/// of a Brick's json5 block (as JSON), its outputs' options an `interact`'s `needs` alone.
#[cfg(test)]
#[derive(Clone, Copy)]
pub(crate) struct TestRule<'a> {
    pub wgsl: &'a str,
    pub declaration: &'a str,
}

/// A [`TestRule`]'s declaration.
#[cfg(test)]
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct TestDeclaration {
    #[serde(default)]
    attributes: Vec<DeclaredAttribute>,
    outputs: Vec<TestOutput>,
}

/// A [`TestDeclaration`]'s output.
#[cfg(test)]
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct TestOutput {
    #[serde(default)]
    id: Option<SlotId>,
    role: SimulationRole,
    #[serde(rename = "type", default)]
    function: SimulationFunction,
    #[serde(default)]
    interact: Option<TestInteract>,
}

#[cfg(test)]
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct TestInteract {
    needs: Need,
}

/// The source of the test rule `rule`, its `inputs` read as a Brick's are, the same in both
/// dimensions.
#[cfg(test)]
pub(crate) fn test_rule_source(rule: TestRule, inputs: &[&str]) -> ParticleRuleSource {
    let declared: Vec<slots::DeclaredInput> =
        serde_json::from_str(&format!("[{}]", inputs.join(", "))).unwrap();
    let declaration: TestDeclaration = serde_json::from_str(rule.declaration).unwrap();
    let outputs = (declaration.outputs.into_iter())
        .map(|output| RuleOutput {
            id: output.id.unwrap_or_else(|| output.role.name()),
            role: output.role,
            function: output.function,
            min_rate: None,
            constraint: None,
            needs: output.interact.map(|interact| interact.needs),
        })
        .collect();
    ParticleRuleSource {
        wgsl: rule.wgsl.to_owned(),
        inputs: PerDimension::same(slots::declared_input_slots(&declared).unwrap()),
        attributes: declaration.attributes,
        outputs,
        modules: SharedModuleResolver::none(),
    }
}

/// [`test_rule_source`] reflected.
#[cfg(test)]
pub(crate) fn test_rule(rule: TestRule, inputs: &[&str]) -> ReflectedRule {
    reflect_rule(&test_rule_source(rule, inputs)).unwrap()
}

#[cfg(test)]
impl ParticleRuleSource {
    /// Its output playing `role`.
    pub(crate) fn output_mut(&mut self, role: SimulationRole) -> &mut RuleOutput {
        (self.outputs.iter_mut())
            .find(|output| output.role == role)
            .unwrap()
    }

    /// Makes its returned members of `id` compose as `compose`.
    pub(crate) fn compose(&mut self, id: &str, compose: slots::Compose) {
        for output in &mut self.outputs {
            let members = match &mut output.function.returns {
                slots::Returns::Implied => continue,
                slots::Returns::One(member) => std::slice::from_mut(member),
                slots::Returns::Members(members) => members.as_mut_slice(),
            };
            for member in members.iter_mut().filter(|member| member.id.as_str() == id) {
                member.compose = compose;
            }
        }
    }

    /// Makes its `interact` read its neighbours within its input `radius`.
    pub(crate) fn read_neighbors_within_radius(&mut self) {
        self.output_mut(SimulationRole::Interact).needs = Some(Need::Neighbors {
            reach: NeighborReach::Radius(SlotId::new("radius").unwrap()),
        });
    }

    /// Makes its `interact` read the neighbours it touches.
    pub(crate) fn read_touching_neighbors(&mut self) {
        self.output_mut(SimulationRole::Interact).needs = Some(Need::Neighbors {
            reach: NeighborReach::Touching,
        });
    }

    pub(crate) fn constraint_options_mut(&mut self) -> &mut ConstraintOptions {
        self.output_mut(SimulationRole::Constraint)
            .constraint
            .get_or_insert_with(ConstraintOptions::default)
    }
}
