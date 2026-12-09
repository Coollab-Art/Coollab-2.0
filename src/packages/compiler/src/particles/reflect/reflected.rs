use crate::particles::{AttributeKey, Derived, Dimension, SizePart};
use slots::{
    Compose, DeclaredEncoding, ElementRole, Encoding, InputSlot, RoleMember, SimulationRole,
    SimulationValue, SlotId, ValueRole, Whose,
};
use std::collections::HashSet;
use utils::{OptionExt, Result};

/// What a stage reads or writes of a particle.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Field {
    /// Never `size`, a derived attribute.
    Role(ElementRole),
    /// Summed over the rules' `force` stages, then integrated.
    Force,
    /// Read only.
    Derived(Derived),
    SizePart(SizePart),
    /// One of the rule's own attributes.
    Custom(SlotId),
}

impl Field {
    /// The field a parameter or a member playing `role` reads or writes; `None` for what a
    /// system passes rather than a particle holds (`rng`, `interact`, `particle_shape`, its clock).
    pub fn of_role(role: &ValueRole) -> Option<Self> {
        Some(match role {
            ValueRole::Element(ElementRole::Size) => Field::Derived(Derived::Size),
            ValueRole::Element(role) => Field::Role(*role),
            ValueRole::Simulation(SimulationValue::NormalizedAge) => {
                Field::Derived(Derived::NormalizedAge)
            }
            ValueRole::Simulation(SimulationValue::BaseSize) => Field::SizePart(SizePart::BaseSize),
            ValueRole::Simulation(SimulationValue::Scale) => Field::SizePart(SizePart::Scale),
            ValueRole::Simulation(SimulationValue::Force) => Field::Force,
            ValueRole::Attribute(id) => Field::Custom(id.clone()),
            ValueRole::Simulation(
                SimulationValue::Rng | SimulationValue::Interact | SimulationValue::ParticleShape,
            )
            | ValueRole::Clock(_) => return None,
        })
    }

    /// Its name, as a role's: what a parameter or a member is named in the WGSL by default.
    pub fn name(&self) -> SlotId {
        match self {
            Field::Role(role) => role.slot_id(),
            Field::Force => ValueRole::Simulation(SimulationValue::Force).name(),
            Field::Derived(derived) => derived.name(),
            Field::SizePart(part) => part.name(),
            Field::Custom(id) => id.clone(),
        }
    }

    /// The attribute it is, shared by every rule: `None` for a custom attribute, which is its
    /// rule instance's, and for `force`, which no particle keeps.
    pub fn shared_attribute(&self) -> Option<AttributeKey> {
        match self {
            Field::Role(role) => Some(AttributeKey::Role(*role)),
            Field::Derived(derived) => Some(AttributeKey::Derived(*derived)),
            Field::SizePart(part) => Some(AttributeKey::SizePart(*part)),
            Field::Force | Field::Custom(_) => None,
        }
    }

    /// The role whose `drive_<role>` toggle turns a rule's writes of it on and off
    /// (`AttributeKey::driven_by`); `None` for a field no toggle drives.
    pub fn driven_by(&self) -> Option<ElementRole> {
        self.shared_attribute()?.driven_by()
    }
}

/// What a stage's function takes as one of its parameters, in order.
#[derive(Clone, PartialEq, Debug)]
pub enum StageParameter {
    /// A field of the particle, or of the neighbour for `interact`, in the encoding its parameter
    /// declares.
    Field {
        field: Field,
        of: Whose,
        encoding: DeclaredEncoding,
    },
    /// Its random state, `ptr<function, u32>`, one per call (`280-Particle Random Draws.md`).
    Rng,
    /// What its rule's `interact` returned, summed over the neighbours.
    NeighborSum,
    /// The duration of the step calling it, in seconds, an `f32`: a substep's when it substeps.
    StepDuration,
    /// The shape of its system's particles, a `u32` (`ParticleShape::index`).
    ParticleShape,
}

/// A member a stage writes.
#[derive(Clone, PartialEq, Debug)]
pub struct StageMember {
    pub field: Field,
    /// Its name in the struct the function returns.
    pub name: String,
    pub compose: Compose,
    /// What its code writes it in.
    pub encoding: DeclaredEncoding,
}

impl StageMember {
    /// The member `declared` is, as its output declares it.
    pub(crate) fn declared(declared: &RoleMember) -> Result<Self> {
        Ok(Self {
            field: Field::of_role(&declared.role).internal_context("a role written of no field")?,
            name: declared.id.to_string(),
            compose: declared.compose,
            encoding: declared.encoding.clone(),
        })
    }
}

/// What a stage writes.
#[derive(Clone, PartialEq, Debug)]
pub struct StageOutput {
    /// The name of the struct its function returns; `None` when it returns its one member's value.
    pub struct_name: Option<String>,
    pub members: Vec<StageMember>,
}

impl StageOutput {
    pub fn fields(&self) -> impl Iterator<Item = &Field> {
        self.members.iter().map(|member| &member.field)
    }

    pub fn member(&self, field: &Field) -> Option<&StageMember> {
        self.members.iter().find(|member| member.field == *field)
    }
}

/// What a neighbour rule reads of the other particles: those within its reach, each given with
/// the particle to its `interact`, whose results are summed for the one stage taking the sum.
#[derive(Clone, PartialEq, Debug)]
pub struct Neighbors {
    pub reach: NeighborReach,
    pub sum: NeighborSum,
    /// The stage taking the sum: `force`, or `constraint`, which then reads its neighbours where
    /// the step's integration put them.
    pub sum_taker: SimulationRole,
}

/// How far a neighbour rule's neighbours are at most.
#[derive(Clone, PartialEq, Debug)]
pub enum NeighborReach {
    /// The radius its input of this id gives: a run-time Length.
    Radius(SlotId),
    /// As far as two particles may be while their shapes touch: the largest extent alive, which
    /// the system computes each step from every particle's `size` and its shape.
    Touching,
}

/// The struct `interact` returns, summed field by field over a particle's neighbours, from zero.
#[derive(Clone, PartialEq, Debug)]
pub struct NeighborSum {
    pub name: String,
    /// Each a number or a vector of numbers.
    pub fields: Vec<String>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Stage {
    pub kind: SimulationRole,
    /// Its output's id.
    pub function_name: String,
    pub parameters: Vec<StageParameter>,
    /// `None` for `emit_count`, `ended`, `interact` and `kill`, which return a count, a verdict
    /// and a neighbour's share.
    pub output: Option<StageOutput>,
    /// The inputs it reads, itself or through a helper: those a kernel calling it takes.
    pub reads: HashSet<SlotId>,
    /// The fields of its output it writes a number known at compile time to, each with that
    /// number: those its only `return` gives a literal (Never Die's `lifetime`).
    pub constant_writes: Vec<(Field, f64)>,
}

impl Stage {
    /// The particle's fields it reads.
    pub fn own_fields(&self) -> impl Iterator<Item = &Field> {
        self.fields_of(Whose::Own)
    }

    /// The neighbour's fields it reads: an `interact`'s.
    pub fn other_fields(&self) -> impl Iterator<Item = &Field> {
        self.fields_of(Whose::Other)
    }

    fn fields_of(&self, whose: Whose) -> impl Iterator<Item = &Field> {
        (self.parameters.iter()).filter_map(move |parameter| match parameter {
            StageParameter::Field { field, of, .. } if *of == whose => Some(field),
            StageParameter::Field { .. }
            | StageParameter::Rng
            | StageParameter::NeighborSum
            | StageParameter::StepDuration
            | StageParameter::ParticleShape => None,
        })
    }

    pub fn written_fields(&self) -> impl Iterator<Item = &Field> {
        self.output.iter().flat_map(StageOutput::fields)
    }

    /// Whether it takes a random state (`StageParameter::Rng`): a kernel calling it creates one
    /// first.
    pub fn takes_rng(&self) -> bool {
        self.parameters.contains(&StageParameter::Rng)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct CustomAttribute {
    pub id: SlotId,
    pub public: bool,
    /// In its rule's dimension: a `Vector` attribute is a `vec2` in 2D, a `vec3` in 3D.
    pub encoding: Encoding,
}

/// What a rule's code holds in one dimension
/// ([`ParticleRule::reflected_in`](super::ParticleRule::reflected_in)): read from its code
/// composed in that dimension.
#[derive(Clone, Debug)]
pub struct ReflectedRule {
    pub dimension: Dimension,
    pub stages: Vec<Stage>,
    /// Its interface's inputs ([`ParticleRule::interface`](super::ParticleRule::interface)), as
    /// `dimension` reads them (`InputSlot::in_dimension`), its toggles included.
    pub inputs: Vec<InputSlot>,
    pub attributes: Vec<CustomAttribute>,
    /// What it reads of its neighbours, for a rule that needs them.
    pub neighbors: Option<Neighbors>,
}

impl ReflectedRule {
    /// Its inputs, its toggles included.
    pub fn inputs(&self) -> &[InputSlot] {
        &self.inputs
    }

    pub fn stage(&self, kind: SimulationRole) -> Option<&Stage> {
        self.stages.iter().find(|stage| stage.kind == kind)
    }

    /// Where its code reads its input `slot` other than in a stage running on one particle -
    /// once a system, or once a spawner - for its author; `None` where every read is a
    /// particle's. A function lifted into such an input would have no position to be called at.
    pub fn read_beyond_a_particle(&self, slot: &SlotId) -> Option<String> {
        if let Some(Neighbors {
            reach: NeighborReach::Radius(radius),
            ..
        }) = &self.neighbors
            && radius == slot
        {
            return Some("the grid its neighbours are found in".to_owned());
        }
        (self.stages.iter())
            .find(|stage| !stage.kind.reads_an_element() && stage.reads.contains(slot))
            .map(|stage| {
                format!(
                    "its `{}`, run once a step for the whole spawner",
                    stage.function_name
                )
            })
    }

    /// Whether one of its stages draws random numbers: a kernel calling it then reads the step
    /// index.
    pub fn draws_random(&self) -> bool {
        self.stages.iter().any(Stage::takes_rng)
    }
}
