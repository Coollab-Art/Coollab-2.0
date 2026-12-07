//! A particle system's shape: what its rules read through a parameter playing `particle_shape`,
//! and what its particle Table carries for its renderers to draw. See
//! `299-Particle Size and Shape.md`.

use crate::hir_graph::GraphBuilder;
use crate::ir::{HirBundleMember, HirConstantDyn};
use crate::pin::{OutputPin, TypedAtConstruction};
use runtime::operations::prelude::EnumDataType;
use serde::{Deserialize, Serialize};

use slots::prelude::{EnumValue, Value};
use slots::{
    Bundle, ByDimension, Encoding, EnumValueBridge, Held, LeafOutput, LeafType, Member, OptionId,
    OutputSlotContract, ProducedEncoding, SlotId, SlotType, Table, ValueType,
};
use utils::{OptionExt, Result};

/// The shape every particle of a system has for its physics, its `size` the sides of the box it
/// fits in: a setting of its particle scene, beside its dimension. Its particle Table carries it
/// ([`shape_member`]), for what Sprites draw it as to read (`slots::Role::ParticleShape`).
#[derive(
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Debug,
    Default,
    Serialize,
    Deserialize,
    EnumValueBridge,
    EnumDataType,
    strum::EnumIter,
)]
#[serde(rename_all = "snake_case")]
pub enum ParticleShape {
    /// The ellipse its `size` bounds, a circle when its sides are equal; for its physics, the
    /// circle of its largest side.
    #[default]
    Disk,
    /// The square its `size` bounds, a rectangle when its sides differ.
    Square,
}

/// The id of the particle Table's member holding its system's shape: one value for the whole
/// Table.
const SHAPE_MEMBER: &str = "particle_shape";

/// The particle Table's member holding its system's shape, which follows its particles into the
/// Tables drawn of them.
pub(super) fn shape_member() -> Result<Member> {
    Ok(Member {
        id: SlotId::new(SHAPE_MEMBER)?,
        slot_type: SlotType::Leaf(LeafType::single(ValueType::Enum)),
        role: None,
    })
}

/// `shape` added to `graph` as the Enum value [`shape_member`] holds: its option, at its position
/// among [`shape_member_contract`]'s options. Code reading it compares that position with its own
/// options, which list the shapes in the same order (the shipped Particle Shape).
pub(super) fn add_shape_value(
    graph: &mut impl GraphBuilder,
    shape: ParticleShape,
) -> Result<OutputPin<TypedAtConstruction>> {
    // TODO(Functions) an Enum wired into an input of code reaches it as the position of its option
    // among the producer's options, not the reader's: remap it by option id at the wire, and
    // `label_only` values (a rust-native enum's) would need no position here, so this becomes the
    // typed `HirConstant::new(shape)` `guidelines/ir-architecture.md` asks of a Rust-native enum
    // ("the enum itself is the constant") instead of a `HirConstantDyn`, which is only for a type
    // that varies.
    let options = ParticleShape::dropdown_options();
    let option =
        (options.get(shape.index() as usize)).internal_context("a particle shape has no option")?;
    let value = Value::Enum(EnumValue::from_option(option));
    Ok(graph.add_dyn_node(HirConstantDyn::new(value)))
}

/// The output contract of [`shape_member`].
pub fn shape_member_contract() -> Result<OutputSlotContract> {
    let mut leaf = LeafOutput::new(
        LeafType::single(ValueType::Enum),
        ProducedEncoding::Fixed(Held::Value(Encoding::Enum)),
    );
    leaf.options = OptionId::normalized_distinct(ParticleShape::labels().iter().copied(), &[]);
    Ok(OutputSlotContract::of_leaves(
        SlotId::new(SHAPE_MEMBER)?,
        ByDimension::Same(leaf),
    ))
}

/// `table`'s member holding its particles' shape ([`shape_member`]), if it has one.
pub(super) fn shape_member_of(table: &Table) -> Option<&Member> {
    (table.members().iter()).find(|member| {
        member.id.as_str() == SHAPE_MEMBER
            && member.slot_type.single_value_type() == Some(&ValueType::Enum)
    })
}

/// The shape `particles` carries ([`shape_member`]), its member taken in `graph`; `None` when it
/// carries none: a Table not of particles, or no Table.
pub fn carried_shape(
    graph: &mut impl GraphBuilder,
    particles: &OutputPin<TypedAtConstruction>,
) -> Option<Result<OutputPin<TypedAtConstruction>>> {
    let table = particles.pin_type().as_data_slot()?.as_table()?;
    let shape = shape_member_of(&table)?;
    let member = HirBundleMember::new(Bundle::clone(&table), &shape.id).and_then(|mut member| {
        member.bundle.connect(particles.clone())?;
        Ok(member)
    });
    Some(member.map(|member| graph.add_dyn_node(member)))
}

/// Whether `member` of a Table is one holding its particles' shape, which a system gives its own
/// particle Table instead of forwarding a population's.
pub(super) fn is_shape_member(member: &Member) -> bool {
    member.id.as_str() == SHAPE_MEMBER
}

impl ParticleShape {
    /// What a rule's parameter playing `particle_shape` holds of it, a `u32`: the shipped module
    /// `coollab::particle_shape` names each (`DISK`, `SQUARE`).
    pub fn index(self) -> u32 {
        match self {
            ParticleShape::Disk => 0,
            ParticleShape::Square => 1,
        }
    }
}
