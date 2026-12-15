//! Particle systems: rules - the outputs of a Brick playing simulation roles
//! (`slots::SimulationRole`), each a WGSL function over one particle whose parameters read it and
//! whose returned members write it by role - reflected and analysed here, in the dimension of the
//! system placing it, planned into a system (`plan_particle_system`) whose kernels are composed
//! from them, run by [`HirParticleSystem`], a call stepping its attributes' states - a fixed
//! population, one particle per row of a Table, or a pool its spawners give birth to (`pool.rs`),
//! its neighbour rules reading each other through the spatial hash grids it builds each step
//! (`grid.rs`) - and drawn by [`HirParticleSprites`], each particle by the ImageFunction wired
//! into its `sprite`. The compiler never sees a Brick file: a format reads one into a
//! [`ParticleRuleSource`]. See `274-Particle Rule Files.md`.

mod bindings;
mod derived;
mod drawn;
mod filter;
mod fixed_population;
mod generated;
mod grid;
mod kernels;
mod pool;
mod reflect;
mod roles;
mod rule_functions;
mod shape;
mod sprites;
mod step;
mod system;
mod system_plan;
mod system_sources;
mod taint;
#[cfg(test)]
mod tests;

#[cfg(test)]
use runtime::{AuthoredId, UiNodePath};

pub use derived::{Derived, SizePart};
pub use filter::{ParticleFilter, is_filtered};
pub use generated::RuleInputKind;
pub use reflect::{
    CustomAttribute, Field, NeighborReach, NeighborSum, Neighbors, ParticleRule, ReflectedRule,
    RuleDeclaration, Stage, StageMember, StageOutput, StageParameter, compile_time_toggle,
    drive_toggle, drive_toggle_id, toggle_is_off,
};
pub use roles::{
    AtBirth, attribute_domain, attribute_shader_type, attribute_shader_type_of, attribute_stored,
    attribute_wgsl_type, force_encoding, role_at_birth, role_code_encoding, role_default_wgsl,
};
pub use shape::{DtyParticleShape, ParticleShape, carried_shape, shape_member_contract};
pub use slots::Dimension;
pub use sprites::HirParticleSprites;
pub use system::{ColumnOverride, HirParticleSystem};
pub use system_plan::{
    Attribute, AttributeKey, Birth, Composition, Conflict, ConflictAt, DeclaredInstance,
    DeclaredSystem, GridKind, GridPlan, Mode, ParticleSystemPlan, PerGrid, Population,
    RuleInstance, SpawnSource, Storage, SystemSource, TableSpawner, Writer, find_conflicts,
    plan_particle_system,
};
pub use system_sources::{
    DeclaredSources, MinRateFrom, ParticlePopulation, ParticleRuleInstance, ParticleSources,
    ParticleTableSpawner, highest_min_rate,
};

use crate::hir_graph::HirGraph;
use crate::ir::{HirConstant, HirCountFromInteger};
use crate::pin::OutputPin;
use crate::wgsl_composer::{CodeEnvironment, SharedModuleResolver};
use runtime::operations::prelude::DtyCount;
use slots::prelude::{FrequencyValue, IntegerValue};
use slots::{
    Carrier, DeclaredInput, DeclaredValueType, Encoding, Form, InputSlot, SimulationFunction,
    SimulationRole, SlotId, SlotType, ValueRole, declared_input_slots,
};
use std::num::NonZeroU32;
use std::sync::Arc;
use utils::{Result, internal_error, unsupported_error, user_error};

/// A particle rule as its format read it: a Brick whose outputs play simulation roles.
#[derive(Clone, Debug)]
pub struct ParticleRuleSource {
    /// Its output functions and helpers. Whatever lines it starts on are the lines naga's errors
    /// name, so a format pads it to the lines of its file.
    pub wgsl: Arc<str>,
    /// The inputs its author declares, in order ([`Self::inputs`]): one naming a ValueType family
    /// (a `Position`, a `Direction`) follows the dimension of the system placing it.
    pub declared_inputs: Vec<DeclaredInput>,
    /// Its custom attributes.
    pub attributes: Vec<DeclaredAttribute>,
    /// Its outputs playing simulation roles, the others left out.
    pub outputs: Vec<RuleOutput>,
    /// What its code's imports resolve through: its holder's.
    pub modules: SharedModuleResolver,
}

impl ParticleRuleSource {
    /// How far from a particle's position its code calls its function input `input`, as it
    /// declares it; `None` where it declares nothing: at the position only.
    pub fn bounds(&self, input: &str) -> Option<&slots::Bounds> {
        (self.declared_inputs.iter())
            .find(|declared| declared.id.as_str() == input)
            .and_then(|declared| declared.bounds.as_ref())
    }

    /// Its inputs, in every dimension: a single value, or a function, which its code calls
    /// (`image(q)`).
    pub fn inputs(&self) -> Result<Vec<InputSlot>> {
        let inputs = declared_input_slots(&self.declared_inputs, Carrier::Data, &|_, _| Ok(None))?;
        for input in &inputs {
            let slot_type = input.contract.slot_type();
            let is_read = match &slot_type {
                SlotType::Leaf(leaf) => *leaf.form() != Form::List,
                SlotType::Bundle { .. } => false,
            };
            if !is_read {
                return Err(unsupported_error!(
                    "an input `{}` of type {slot_type} of a particle rule",
                    input.contract.id
                )
                .fix("declare it a single value, or a function"));
            }
        }
        Ok(inputs)
    }

    /// What its code is composed in, in `dimension`: its modules, `builtin::mix` mixing in the
    /// one encoding its outputs write their value in, where they write one
    /// ([`Self::computed_encoding`]).
    pub(crate) fn environment(&self, dimension: Dimension) -> Result<CodeEnvironment> {
        let environment = CodeEnvironment::new(self.modules.clone(), Some(dimension));
        Ok(match self.computed_encoding(dimension)? {
            Some(encoding) => environment.computing(encoding, None),
            None => environment,
        })
    }

    /// The one encoding its outputs write their value in, in `dimension`: each writing one
    /// element role, all in one encoding. `None` otherwise.
    fn computed_encoding(&self, dimension: Dimension) -> Result<Option<Encoding>> {
        let mut computed = None;
        for output in &self.outputs {
            let members = output.function.returned_members(output.role);
            let [member] = &*members else {
                return Ok(None);
            };
            let ValueRole::Element(role) = member.role else {
                return Ok(None);
            };
            let encoding = role_code_encoding(role, dimension, &member.encoding)?;
            if computed.is_some_and(|computed| computed != encoding) {
                return Ok(None);
            }
            computed = Some(encoding);
        }
        Ok(computed)
    }
}

/// An output of a Brick playing a simulation role.
#[derive(Clone, Debug)]
pub struct RuleOutput {
    /// The name of its WGSL function.
    pub id: SlotId,
    pub role: SimulationRole,
    pub function: SimulationFunction,
    /// What it declares of itself for its role, which [`Self::new`] checks is its role's.
    pub options: RoleOptions,
}

impl RuleOutput {
    /// An output playing `role`, named `declared_id`, else its role's name. An internal error for
    /// `options` of another role than `role`.
    pub fn new(
        declared_id: Option<SlotId>,
        role: SimulationRole,
        function: SimulationFunction,
        options: RoleOptions,
    ) -> Result<Self> {
        let options_role = match &options {
            RoleOptions::Force { .. } => Some(SimulationRole::Force),
            RoleOptions::Constraint { .. } => Some(SimulationRole::Constraint),
            RoleOptions::Interact(_) => Some(SimulationRole::Interact),
            RoleOptions::None => None,
        };
        let fits = match options_role {
            Some(options_role) => options_role == role,
            None => RoleOptions::of_no_choice(role).is_some(),
        };
        if !fits {
            return Err(internal_error!(
                "an output playing `{role}` with the options {options:?}"
            ));
        }
        Ok(Self {
            id: declared_id.unwrap_or_else(|| role.name()),
            role,
            function,
            options,
        })
    }
}

/// What an output declares of itself for its role, beside its function.
#[derive(Clone, Debug, PartialEq)]
pub enum RoleOptions {
    Force {
        /// The rate below which it misbehaves (a stiff spring exploding): a system steps at least
        /// this often.
        min_rate: Option<FrequencyValue>,
    },
    Constraint {
        options: ConstraintOptions,
        /// The rate below which it misbehaves (a collider tunnelled through).
        min_rate: Option<FrequencyValue>,
    },
    /// How far the neighbours an `interact` reads are.
    Interact(NeighborReach),
    /// A role declaring nothing of itself.
    None,
}

impl RoleOptions {
    /// The options of an output playing `role` that declares none; `None` for an `interact`,
    /// which must say how far its neighbours are.
    pub fn of_no_choice(role: SimulationRole) -> Option<Self> {
        Some(match role {
            SimulationRole::Force => RoleOptions::Force { min_rate: None },
            SimulationRole::Constraint => RoleOptions::Constraint {
                options: ConstraintOptions::default(),
                min_rate: None,
            },
            SimulationRole::Interact => return None,
            SimulationRole::EmitCount
            | SimulationRole::Ended
            | SimulationRole::Spawn
            | SimulationRole::Init
            | SimulationRole::Evolve
            | SimulationRole::Kill => RoleOptions::None,
        })
    }

    /// The rate below which it misbehaves.
    pub fn min_rate(&self) -> Option<&FrequencyValue> {
        match self {
            RoleOptions::Force { min_rate } | RoleOptions::Constraint { min_rate, .. } => {
                min_rate.as_ref()
            }
            RoleOptions::Interact(_) | RoleOptions::None => None,
        }
    }
}

/// What a `constraint` declares of itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConstraintOptions {
    /// It must hold at the end of a step (a bound, a collision): it runs after the soft ones, and
    /// one reading no neighbour also on the positions a step starts from.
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

/// A custom attribute, as its Brick declares it in its `attributes`.
#[derive(Clone, Debug, PartialEq)]
pub struct DeclaredAttribute {
    pub id: SlotId,
    pub value_type: DeclaredValueType,
    /// Also a column of the system's output Table, `<instance>.<id>`.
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
        // An Enum's options would need declaring.
        (Encoding::of_shader_value(value_type))
            .filter(|encoding| encoding.stores(&value_type))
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

/// The path of the UiNode `AuthoredId::new(site, counter)` of the scene compiled.
#[cfg(test)]
pub(crate) fn ui_node_path(site: u64, counter: u64) -> UiNodePath {
    UiNodePath::of_ui_node(AuthoredId::new(site, counter))
}

/// A Length input `radius`, as a Brick declares it: the radius of a neighbour rule reading its
/// neighbours within it (`ParticleRuleSource::read_neighbors_within_radius`).
#[cfg(test)]
pub(crate) const RADIUS_INPUT: &str = r#"{"id": "radius", "type": "Length", "default": 0.1}"#;

/// The inputs of a rule declaring [`RADIUS_INPUT`] alone.
#[cfg(test)]
pub(crate) fn radius_inputs() -> Vec<DeclaredInput> {
    test_inputs(&[RADIUS_INPUT])
}

/// The inputs `declared`, each declared as a Brick declares it.
#[cfg(test)]
fn test_inputs(declared: &[&str]) -> Vec<DeclaredInput> {
    serde_json::from_str(&format!("[{}]", declared.join(", "))).unwrap()
}

/// A test rule: its WGSL, and its outputs as JSON, `{"outputs": [{"role": "force", "type":
/// {..}}]}`, each an `id`, a `role` and a `type` as a Brick declares them. Every attribute its
/// outputs name is a private Number, and an `interact` reads the neighbours it touches: a test
/// wanting otherwise changes its [`ParticleRuleSource`].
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
    function: slots::SimulationFunctionShape,
}

/// The source of the test rule `rule`, its `inputs` declared as a Brick's are, its imports
/// resolved through the tests' modules (`test_modules`).
#[cfg(test)]
pub(crate) fn test_rule_source(rule: TestRule, inputs: &[&str]) -> ParticleRuleSource {
    let declaration: TestDeclaration = serde_json::from_str(rule.declaration).unwrap();
    let outputs: Vec<RuleOutput> = (declaration.outputs.into_iter())
        .map(|output| {
            let options = RoleOptions::of_no_choice(output.role)
                .unwrap_or(RoleOptions::Interact(NeighborReach::Touching));
            let function = SimulationFunction::try_from(output.function).unwrap();
            RuleOutput::new(output.id, output.role, function, options).unwrap()
        })
        .collect();
    let mut attributes: Vec<DeclaredAttribute> = Vec::new();
    for output in &outputs {
        let parameters = (output.function.parameters.iter()).map(|parameter| &parameter.role);
        let returned = output.function.returned_members(output.role);
        for role in parameters.chain(returned.iter().map(|member| &member.role)) {
            if let slots::ValueRole::Attribute(id) = role
                && !attributes.iter().any(|attribute| attribute.id == *id)
            {
                attributes.push(DeclaredAttribute {
                    id: id.clone(),
                    value_type: DeclaredValueType::Exact(slots::ValueType::Number),
                    public: false,
                });
            }
        }
    }
    ParticleRuleSource {
        wgsl: Arc::from(rule.wgsl),
        declared_inputs: test_inputs(inputs),
        attributes,
        outputs,
        modules: test_modules(),
    }
}

/// The rule of [`test_rule_source`].
#[cfg(test)]
pub(crate) fn test_rule(rule: TestRule, inputs: &[&str]) -> ParticleRule {
    ParticleRule::new(test_rule_source(rule, inputs)).unwrap()
}

/// `source`'s declarations verified and its code reflected in `dimension`, as a system of
/// `dimension` reads it ([`ParticleRule::reflected_in`]).
#[cfg(test)]
pub(crate) fn reflect_rule(
    source: &ParticleRuleSource,
    dimension: Dimension,
) -> Result<ReflectedRule> {
    let rule = ParticleRule::new(source.clone())?;
    Ok((**rule.reflected_in(dimension)?).clone())
}

/// A test rule, as a system of `dimension` places it.
#[cfg(test)]
pub(crate) struct PlacedRule {
    pub rule: ParticleRule,
    pub dimension: Dimension,
}

#[cfg(test)]
impl PlacedRule {
    /// `source`'s rule, placed in `dimension`.
    pub(crate) fn new(source: ParticleRuleSource, dimension: Dimension) -> Self {
        Self {
            rule: ParticleRule::new(source).unwrap(),
            dimension,
        }
    }

    pub(crate) fn reflected(&self) -> &ReflectedRule {
        self.rule.reflected_in(self.dimension).unwrap()
    }

    /// Its instance placed by the UiNode `ui_node_path(0, counter)`, driving every role and
    /// filtering nothing.
    pub(crate) fn instance(&self, counter: u64) -> RuleInstance<'_> {
        RuleInstance {
            id: ui_node_path(0, counter),
            declaration: &self.rule.declaration,
            reflected: self.reflected(),
            undriven: std::collections::HashSet::new(),
            filter: ParticleFilter::default(),
            lifted_inputs: std::collections::HashSet::new(),
        }
    }
}

/// The modules the tests' rules import: `test::random`, drawing from a rule's random state, and
/// `test::dimension`, written once per dimension. Small stand-ins for the shipped library's, which
/// the compiler never reads: the shipped modules are tested where a format reads them.
#[cfg(test)]
pub(crate) fn test_modules() -> SharedModuleResolver {
    SharedModuleResolver::new(crate::StaticModules(&[
        (
            "test::random",
            None,
            r"fn random(rng: ptr<function, u32>) -> f32 {
    *rng = *rng * 747796405u + 2891336453u;
    return f32(*rng >> 8u) * (1.0 / 16777216.0);
}
fn random_direction(rng: ptr<function, u32>) -> Direction {
    return normalize(Direction(random(rng) + 0.5));
}
fn random_in_ball(rng: ptr<function, u32>) -> Vector { return Vector(random(rng) - 0.5); }
",
        ),
        (
            "test::dimension",
            Some(Dimension::Two),
            "fn largest_side(size: vec2<f32>) -> f32 { return max(size.x, size.y); }\n",
        ),
        (
            "test::dimension",
            Some(Dimension::Three),
            "fn largest_side(size: vec3<f32>) -> f32 { return max(max(size.x, size.y), size.z); }\n",
        ),
    ]))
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
        self.output_mut(SimulationRole::Interact).options =
            RoleOptions::Interact(NeighborReach::Radius(SlotId::new("radius").unwrap()));
    }

    /// Makes its `interact` read the neighbours it touches.
    pub(crate) fn read_touching_neighbors(&mut self) {
        self.output_mut(SimulationRole::Interact).options =
            RoleOptions::Interact(NeighborReach::Touching);
    }

    pub(crate) fn constraint_options_mut(&mut self) -> &mut ConstraintOptions {
        let RoleOptions::Constraint { options, .. } =
            &mut self.output_mut(SimulationRole::Constraint).options
        else {
            panic!("a constraint of no constraint options");
        };
        options
    }

    /// Makes its output playing `role` ask to be stepped at least at `min_rate`.
    pub(crate) fn set_min_rate(&mut self, role: SimulationRole, rate: FrequencyValue) {
        match &mut self.output_mut(role).options {
            RoleOptions::Force { min_rate } | RoleOptions::Constraint { min_rate, .. } => {
                *min_rate = Some(rate);
            }
            RoleOptions::Interact(_) | RoleOptions::None => panic!("`{role}` has no minimum rate"),
        }
    }
}
