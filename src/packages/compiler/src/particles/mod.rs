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
pub use dimension::Dimension;
use dimension::{rotation_encoding, vector_encoding, vector_wgsl_type};
pub use filter::{ParticleFilter, is_filtered};
pub use generated::RuleInputKind;
pub use reflect::{
    CustomAttribute, Field, NeighborReach, NeighborSum, Neighbors, ParticleRule, ReflectedRule,
    Stage, StageMember, StageOutput, StageParameter, compile_time_toggle, drive_toggle,
    drive_toggle_id, toggle_is_off,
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
use slots::{
    DeclaredInput, DeclaredValueType, Encoding, Form, InputSlot, SimulationFunction,
    SimulationRole, SlotId, SlotType, ValueType, declared_input_slots,
};
use std::num::NonZeroU32;
use std::sync::Arc;
use utils::{Result, ResultExt, internal_error, unsupported_error, user_error};

/// A particle rule as its format read it: a Brick whose outputs play simulation roles.
#[derive(Clone, Debug)]
pub struct ParticleRuleSource {
    /// Its output functions and helpers. Whatever lines it starts on are the lines naga's errors
    /// name, so a format pads it to the lines of its file.
    pub wgsl: Arc<str>,
    /// The inputs its author declares, in order, read in the dimension of the system placing it
    /// ([`Self::inputs`]): they differ only in the ValueType of an input naming a ValueType family
    /// (a `Position`, a `Direction`).
    pub declared_inputs: Vec<DeclaredInput>,
    /// Its custom attributes.
    pub attributes: Vec<DeclaredAttribute>,
    /// Its outputs playing simulation roles, the others left out.
    pub outputs: Vec<RuleOutput>,
    /// What its code's imports resolve through: its holder's.
    pub modules: SharedModuleResolver,
}

impl ParticleRuleSource {
    /// Its inputs, as `dimension` reads them: a single value, or an image of colours, which its
    /// code samples (`sample_<id>`, `uv_in_<id>`).
    // TODO(Particles) Each input's span (a json5 parser reporting positions), to attach its file
    // line to its errors again, as the rest of a Brick's diagnostics do.
    pub fn inputs(&self, dimension: Dimension) -> Result<Vec<InputSlot>> {
        let inputs = declared_input_slots(&self.declared_inputs, dimension)?;
        for input in &inputs {
            let slot_type = input.contract.slot_type();
            let is_read = match &slot_type {
                SlotType::Leaf(leaf) => {
                    *leaf.form() == Form::Value
                        || (leaf.is_image() && *leaf.value_type() == ValueType::Color)
                }
                SlotType::Bundle { .. } => false,
            };
            if !is_read {
                return Err(unsupported_error!(
                    "an input `{}` of type {slot_type} of a Brick playing simulation roles",
                    input.contract.id
                )
                .fix("declare it a single value, or an image of colours"))
                .context("in the json5 block");
            }
        }
        Ok(inputs)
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
/// resolved through the shipped library's modules (`test_modules`).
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
            rule: &self.rule,
            reflected: self.reflected(),
            undriven: std::collections::HashSet::new(),
            filter: ParticleFilter::default(),
        }
    }
}

/// The modules of the shipped library a rule imports, `coollab::random`, `coollab::dimension` -
/// its two files - and `coollab::particle_shape`, as the library reads them.
#[cfg(test)]
pub(crate) fn test_modules() -> SharedModuleResolver {
    SharedModuleResolver::new(ShippedModules)
}

#[cfg(test)]
struct ShippedModules;

#[cfg(test)]
impl crate::ModuleResolver for ShippedModules {
    fn resolve(
        &self,
        path: &crate::ModulePath,
        dimension: Option<Dimension>,
    ) -> Result<Option<crate::ResolvedModule<'_>>> {
        let wgsl = match (path.to_string().as_str(), dimension) {
            ("coollab::random", _) => {
                include_str!("../../../../apps/editor/res/Library/Modules/random.wgsl")
            }
            ("coollab::particle_shape", _) => {
                include_str!("../../../../apps/editor/res/Library/Modules/particle_shape.wgsl")
            }
            ("coollab::dimension", Some(Dimension::Two)) => {
                include_str!("../../../../apps/editor/res/Library/Modules/dimension/2d.wgsl")
            }
            ("coollab::dimension", Some(Dimension::Three)) => {
                include_str!("../../../../apps/editor/res/Library/Modules/dimension/3d.wgsl")
            }
            ("coollab::dimension", None) => {
                return Err(user_error!(
                    "`coollab::dimension` imported by code of no dimension"
                ));
            }
            _ => return Ok(None),
        };
        Ok(Some(crate::ResolvedModule {
            wgsl: Arc::from(wgsl),
            imports: Box::new(self),
        }))
    }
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
