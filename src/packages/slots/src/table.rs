use crate::prelude::{ColorValue, RadianceValue};
use crate::slot_type::MemberMatch;
use crate::{
    BoolWidth, Bundle, CoordinateSpace, DirectionStorage, ElementRole, Encoding, FloatWidth,
    IntWidth, Member, NormalizedWidth, Role, SimpleType, SlotType, TimeEncoding, TypeKind,
};
use std::ops::Deref;
use utils::{Result, ResultExt, internal_error, unsupported_error, user_error};

/// A Bundle known to be a Table: its columns, buffers sharing one length,
/// and members applying to the whole Table, single values (a sample rate).
/// Built only by [`Table::new`] or checked from a Bundle
/// ([`Table::try_from`]), so what takes one never checks it again.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Table(Bundle);

impl Table {
    /// A Table of `columns` and `table_wide` members. A user error on a
    /// column that is not a buffer, or a table-wide member that is not a
    /// single value.
    pub fn new(columns: Vec<Member>, table_wide: Vec<Member>) -> Result<Self> {
        if let Some(column) = columns
            .iter()
            .find(|column| column.slot_type.column_type().is_none())
        {
            return Err(user_error!(
                "the column `{}` of a Table is not a buffer",
                column.id
            ));
        }
        if let Some(value) = table_wide
            .iter()
            .find(|value| value.slot_type.single_kind().is_none())
        {
            return Err(user_error!(
                "`{}`, a value of a whole Table, is not a single value",
                value.id
            ));
        }
        Ok(Self(Bundle::new(
            columns.into_iter().chain(table_wide).collect(),
            true,
        )?))
    }

    pub fn slot_type(&self) -> SlotType {
        SlotType::bundle(self.0.clone())
    }

    /// This Table with the members of `added` beside its own: each replacing
    /// its member of the same id, where it is, the others after them, in
    /// order. A user error when the two give two members one archetype part.
    pub fn with_columns_of(&self, added: &Table) -> Result<Table> {
        let replacing = |member: &Member| {
            added
                .members()
                .iter()
                .find(|replacing| replacing.id == member.id)
                .unwrap_or(member)
                .clone()
        };
        let kept = self.members().iter().map(replacing);
        let beside = added
            .members()
            .iter()
            .filter(|member| !self.members().iter().any(|own| own.id == member.id))
            .cloned();
        Ok(Self(Bundle::new(kept.chain(beside).collect(), true)?))
    }

    /// The leaf ([`SlotType::leaves`]) of its member `column`, where a
    /// value of the Table holds it.
    pub fn leaf_of(&self, column: &Member) -> Result<usize> {
        self.leaf_range(&column.id)
            .map(|range| range.start)
            .ok_or_else(|| internal_error!("the member `{}` is no part of its Table", column.id))
    }

    /// The column naming each row: the one playing `ElementRole::Id`, else
    /// the one of its id, `element_id`. `None` when it has none, or two
    /// play the role.
    pub fn element_id_column(&self) -> Option<&Member> {
        self.column_with_role(ElementRole::Id)
    }

    /// The column playing `role`, else the one named like it (`position`). `None` when it has
    /// none, or two play the role.
    pub fn column_with_role(&self, role: ElementRole) -> Option<&Member> {
        let wanted = Member {
            id: role.slot_id(),
            // Unread by the search, which matches by role then by id.
            slot_type: SlotType::column_of(TypeKind::Number),
            role: Some(Role::Element(role)),
        };
        match self.0.find(&wanted) {
            MemberMatch::Found(found) if found.slot_type.column_type().is_some() => Some(found),
            MemberMatch::Found(_) | MemberMatch::Missing | MemberMatch::Ambiguous => None,
        }
    }
}

impl Deref for Table {
    type Target = Bundle;
    fn deref(&self) -> &Bundle {
        &self.0
    }
}

impl From<Table> for Bundle {
    fn from(table: Table) -> Bundle {
        table.0
    }
}

/// A user error on a Bundle whose members share no length, or one that is
/// neither a column nor a single value.
impl TryFrom<Bundle> for Table {
    type Error = utils::Error;
    fn try_from(bundle: Bundle) -> Result<Self> {
        if !bundle.has_shared_extent() {
            return Err(user_error!(
                "a Bundle whose members share no length is no Table"
            ));
        }
        if let Some(member) = bundle.members().iter().find(|member| {
            member.slot_type.column_type().is_none() && member.slot_type.single_kind().is_none()
        }) {
            return Err(user_error!(
                "the member `{}` of a Table is neither a column nor a single value",
                member.id
            ));
        }
        Ok(Self(bundle))
    }
}

impl SlotType {
    /// The Table it is; `None` for any other type, an optional Bundle
    /// included.
    pub fn as_table(&self) -> Option<Table> {
        match self {
            SlotType::Bundle {
                bundle,
                optional: false,
            } => Table::try_from(bundle.clone()).ok(),
            SlotType::Bundle { optional: true, .. } | SlotType::Simple(_) => None,
        }
    }
}

impl SimpleType {
    /// How each value of a Table's column of this type is stored, its shape
    /// aside: what a CSV is parsed into, a function applied to every row
    /// gathers into, and an authored table stores - its
    /// [`Self::value_encoding`], for the kinds a column holds. Errs on a type
    /// a column can't hold yet.
    // TODO(Tables) the kinds a column does not hold yet, which a CSV would
    // need a form of in text.
    pub fn column_encoding(&self) -> Result<Encoding> {
        match self.kind() {
            // sRGB in [0, 1], what a CSV's colours usually are: the parser
            // refuses a component outside it.
            TypeKind::Color => Ok(match self.wrappers().with_alpha {
                true => Encoding::SRGB_F64_STRAIGHT,
                false => Encoding::SRGB_F64_OPAQUE,
            }),
            kind @ (TypeKind::Radiance
            | TypeKind::Normalized
            | TypeKind::TimePoint
            | TypeKind::Duration
            | TypeKind::Date
            | TypeKind::Event) => Err(unsupported_error!("a Table's column of {kind:?}")),
            _ => self
                .value_encoding()
                .with_context(|| format!("a Table's column of {:?}", self.kind())),
        }
    }

    /// The 64-bit form the CPU holds one value of this type in, its shape
    /// aside. Errs on a type with none yet.
    // TODO(Slots) every kind, once each has the form its values are held in
    // (a unit, a space).
    pub fn value_encoding(&self) -> Result<Encoding> {
        let encoding = match self.kind() {
            TypeKind::Color => return Ok(ColorValue::ENCODING),
            TypeKind::Radiance => return Ok(RadianceValue::ENCODING),
            TypeKind::Normalized => Encoding::Normalized(NormalizedWidth::F64),
            TypeKind::TimePoint => Encoding::TimePoint(TimeEncoding::NanosecondsI64),
            TypeKind::Duration => Encoding::Duration(TimeEncoding::NanosecondsI64),
            TypeKind::Date => Encoding::Date,
            TypeKind::Number => Encoding::Number(FloatWidth::F64),
            TypeKind::Integer => Encoding::Integer(IntWidth::I64),
            TypeKind::Text => Encoding::Text,
            TypeKind::Enum => Encoding::Enum,
            TypeKind::Bool => Encoding::Bool(BoolWidth::Native),
            TypeKind::Event => Encoding::Event(BoolWidth::Native),
            TypeKind::Vector2 => Encoding::Vector2(FloatWidth::F64),
            TypeKind::Vector3 => Encoding::Vector3(FloatWidth::F64),
            TypeKind::Vector4 => Encoding::Vector4(FloatWidth::F64),
            TypeKind::Direction2D => Encoding::Direction2D(FloatWidth::F64),
            // A value set on an input is in the scene's frame.
            TypeKind::Direction3D => Encoding::Direction3D {
                storage: DirectionStorage::Float(FloatWidth::F64),
                space: CoordinateSpace::World,
            },
            kind => return Err(unsupported_error!("a single value of {kind:?}")),
        };
        match self.wrappers().with_alpha {
            true => Err(unsupported_error!(
                "a single value of {:?} with alpha",
                self.kind()
            )),
            false => Ok(encoding),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SlotId;

    fn member(id: &str, slot_type: SlotType) -> Member {
        Member {
            id: SlotId::new(id).unwrap(),
            slot_type,
            role: None,
        }
    }

    #[test]
    fn a_column_is_found_by_its_role_then_by_its_name() {
        let speed = Member {
            role: Some(Role::Element(ElementRole::Velocity)),
            ..member("speed", SlotType::column_of(TypeKind::Number))
        };
        let table = Table::new(
            vec![
                speed,
                member("position", SlotType::column_of(TypeKind::Number)),
            ],
            Vec::new(),
        )
        .unwrap();
        let found = |role| {
            table
                .column_with_role(role)
                .map(|column| column.id.as_str())
        };
        assert_eq!(found(ElementRole::Velocity), Some("speed"));
        assert_eq!(found(ElementRole::Position), Some("position"));
        assert_eq!(found(ElementRole::Color), None);
    }

    #[test]
    fn only_columns_and_single_values_make_a_table() {
        let column = member("x", SlotType::column_of(TypeKind::Number));
        let single = member("rate", SlotType::single(TypeKind::Number));
        let image = member("image", SlotType::RADIANCE_IMAGE);
        assert!(Table::new(vec![column.clone()], vec![single.clone()]).is_ok());
        assert!(Table::new(vec![single.clone()], vec![]).is_err());
        assert!(Table::new(vec![column.clone()], vec![column.clone()]).is_err());
        let loose = Bundle::new(vec![column.clone()], false).unwrap();
        assert!(Table::try_from(loose).is_err());
        let images = Bundle::new(vec![image], true).unwrap();
        assert!(Table::try_from(images).is_err());
    }
}
