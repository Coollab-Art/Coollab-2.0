//! A particle system's shape: what its rules read as `PARTICLE_SHAPE_IS_BOX`, and what its particle
//! Table carries for its renderers to draw. See `299-Particle Size and Shape.md`.

use runtime::operations::prelude::EnumDataType;
use serde::{Deserialize, Serialize};

use slots::{
    Encoding, EnumValueBridge, Member, OptionId, OutputContent, OutputSlotContract, Produces,
    SimpleType, SlotId, SlotType, Table, ValueType,
};
use utils::Result;

/// The shape every particle of a system has for its physics, its `size` the sides of the box it
/// fits in: a setting of its particle scene, beside its dimension. Its particle Table carries it
/// ([`shape_member`]), which a renderer draws by default.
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
    /// The rectangle, or box, of sides its `size`.
    Box,
}

/// The id of the particle Table's member holding its system's shape: one value for the whole
/// Table.
const SHAPE_MEMBER: &str = "particle_shape";

/// The particle Table's member holding its system's shape, which follows its particles into the
/// Tables drawn of them.
pub(super) fn shape_member() -> Result<Member> {
    Ok(Member {
        id: SlotId::new(SHAPE_MEMBER)?,
        slot_type: SlotType::Simple(SimpleType::single(ValueType::Enum)),
        role: None,
    })
}

/// The output contract of [`shape_member`].
pub(super) fn shape_member_contract() -> Result<OutputSlotContract> {
    let mut contract = OutputSlotContract::new(
        SlotId::new(SHAPE_MEMBER)?,
        SimpleType::single(ValueType::Enum),
        Produces::Fixed(Encoding::Enum),
    );
    if let OutputContent::Simple(simple) = &mut contract.content {
        simple.options =
            OptionId::normalized_distinct(ParticleShape::labels().iter().copied(), &[]);
    }
    Ok(contract)
}

/// `table`'s member holding its particles' shape ([`shape_member`]), if it has one.
pub(super) fn shape_member_of(table: &Table) -> Option<&Member> {
    (table.members().iter()).find(|member| {
        member.id.as_str() == SHAPE_MEMBER
            && member.slot_type.single_kind() == Some(&ValueType::Enum)
    })
}

/// Whether `member` of a Table is one holding its particles' shape, which a system gives its own
/// particle Table instead of forwarding a population's.
pub(super) fn is_shape_member(member: &Member) -> bool {
    member.id.as_str() == SHAPE_MEMBER
}

/// The constant a rule reads its system's shape through, a physical rule branching on it.
pub(super) const SHAPE_CONSTANT: &str = "PARTICLE_SHAPE_IS_BOX";

/// The WGSL declaring [`SHAPE_CONSTANT`] for `shape`.
pub(super) fn shape_declaration_wgsl(shape: ParticleShape) -> String {
    format!(
        "const {SHAPE_CONSTANT} = {};\n",
        shape == ParticleShape::Box
    )
}
