//! Tables with a name of their own, which a widget, a reader and a pin label know them by
//! ([`NamedTable`]): the keys of a function shaped by hand, `KeyframeTable<T>`, each row a key - its
//! `position`, its `value`, and the `interpolation` of the segment it starts (its "out" side), with
//! the Bezier handles of a scalar `T`. And rows written by hand, a Table's declared default
//! ([`TableRows`]). See `323-Keyframes.md`.

use crate::prelude::{EnumOption, EnumValue, Value};
use crate::{
    AcceptedEncodings, BundleContract, ByDimension, EnumValueBridge, InputSlotContract, LeafInput,
    LeafType, Member, OptionId, ReadPoint, SlotId, SlotType, Table, ValueType,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use utils::{Result, ResultExt, user_error};

/// A Table type known by its name and its type parameter, its members derived from them.
/// Matched structurally all the same: a Table of its members is one.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum NamedTable {
    /// The keys of a function of a number giving a `T`, shaped by hand (a Keyframes, a Color
    /// Gradient): one row per key, in any order - packed for a shader sorted by `position`.
    KeyframeTable(ValueType),
}

/// The ids of a `KeyframeTable`'s members.
pub struct KeyframeTable;

impl KeyframeTable {
    pub const POSITION: &str = "position";
    /// The key's value: a colour's cell sRGB, straight, in [0, 1] (`LeafType::column_storage`),
    /// packed for a shader into the encoding its reader declares beside its Table (`compiler`'s
    /// `RowLayout::of_named`).
    // TODO(Tables) a colour key past 1 (HDR): `Color Ramp.md`.
    pub const VALUE: &str = "value";
    /// How the segment the key starts goes to the next key ([`Interpolation`]).
    pub const INTERPOLATION: &str = "interpolation";
    /// A scalar key's Bezier handles, offsets from the key in (position, value).
    pub const LEFT_HANDLE: &str = "left_handle";
    pub const RIGHT_HANDLE: &str = "right_handle";

    /// Whether the keys of `value_type` have Bezier handles: a scalar number's
    /// (`ValueType::is_scalar_number`), whose segment a curve drawn in (position, value) shapes. A
    /// colour, an angle, a position mix their own way.
    pub fn has_handles(value_type: ValueType) -> bool {
        value_type.is_scalar_number()
    }
}

/// How the segment a key starts goes to the next key, an option numbered by its position here.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, crate::EnumValueBridge)]
pub enum Interpolation {
    /// The key's value, up to the next key: a jump there.
    Constant,
    /// A mix of the two keys' values (`builtin::mix`): a straight line, the short way round for a
    /// periodic axis.
    Linear,
    /// A cubic Bezier curve through the two keys, shaped by their handles: a scalar `T`'s only.
    Bezier,
}

impl Interpolation {
    /// Its option, of the number a shader reads it as (`EnumValueBridge::dropdown_options`).
    pub fn option(self) -> EnumOption {
        let as_int = (Self::variants().iter().zip(0..))
            .find_map(|(variant, position)| (*variant == self).then_some(position))
            .unwrap_or_default();
        EnumOption {
            as_int,
            as_string: self.label().to_owned(),
            shown_as: None,
        }
    }

    /// The one a cell holds as the option of number `as_int`; `None` for no option's.
    pub fn from_int(as_int: i64) -> Option<Self> {
        Self::variants().get(usize::try_from(as_int).ok()?).copied()
    }

    /// Those a key of `value_type` may use: Bezier only where its keys have handles.
    pub fn usable_by(value_type: ValueType) -> impl Iterator<Item = Self> {
        (Self::variants().iter().copied()).filter(move |interpolation| {
            *interpolation != Interpolation::Bezier || KeyframeTable::has_handles(value_type)
        })
    }

    /// The options of those a key of `value_type` may use ([`Self::usable_by`]).
    pub fn options_of(value_type: ValueType) -> Vec<EnumOption> {
        Self::usable_by(value_type).map(Self::option).collect()
    }
}

impl NamedTable {
    /// The name a `KeyframeTable<T>` is written and read by.
    pub const KEYFRAME_TABLE: &str = "KeyframeTable";

    /// What the user reads it as: `KeyframeTable<Color>`.
    pub fn label(&self) -> String {
        match self {
            NamedTable::KeyframeTable(value_type) => {
                format!("{}<{}>", Self::KEYFRAME_TABLE, value_type.label())
            }
        }
    }

    /// The ValueType it is parameterised by.
    pub fn parameter(&self) -> ValueType {
        match self {
            NamedTable::KeyframeTable(value_type) => *value_type,
        }
    }

    /// The same Table, of another parameter.
    pub fn with_parameter(self, value_type: ValueType) -> Self {
        match self {
            NamedTable::KeyframeTable(_) => NamedTable::KeyframeTable(value_type),
        }
    }

    /// Its members, each a column, in order: the type of one value of each, and an Enum's options.
    pub fn columns(&self) -> Result<Vec<(SlotId, LeafType, Vec<EnumOption>)>> {
        let NamedTable::KeyframeTable(value_type) = *self;
        let column = |id: &str,
                      value_type: ValueType,
                      options: Vec<EnumOption>|
         -> Result<(SlotId, LeafType, Vec<EnumOption>)> {
            Ok((SlotId::new(id)?, LeafType::single(value_type), options))
        };
        let value = LeafType::single(value_type).with_alpha_if(value_type.is_color());
        let mut columns = vec![
            column(KeyframeTable::POSITION, ValueType::Number, Vec::new())?,
            (SlotId::new(KeyframeTable::VALUE)?, value, Vec::new()),
            column(
                KeyframeTable::INTERPOLATION,
                ValueType::Enum,
                Interpolation::options_of(value_type),
            )?,
        ];
        if KeyframeTable::has_handles(value_type) {
            columns.push(column(
                KeyframeTable::LEFT_HANDLE,
                ValueType::Vector2,
                Vec::new(),
            )?);
            columns.push(column(
                KeyframeTable::RIGHT_HANDLE,
                ValueType::Vector2,
                Vec::new(),
            )?);
        }
        Ok(columns)
    }

    /// Its type: a Table of its columns, named after it.
    pub fn slot_type(&self) -> Result<SlotType> {
        let members = (self.columns()?.into_iter())
            .map(|(id, leaf, _)| Member {
                id,
                slot_type: SlotType::Leaf(leaf.in_form(crate::Form::List)),
                role: None,
            })
            .collect();
        let table = Table::new(members, Vec::new())?;
        Ok(SlotType::bundle(crate::Bundle::from(table).named(*self)))
    }

    /// An input `id` taking it: each column accepting any encoding, which its reader converts.
    pub fn input_contract(&self, id: SlotId) -> Result<InputSlotContract> {
        let members = (self.columns()?.into_iter())
            .map(|(member, leaf, options)| {
                InputSlotContract::of_leaves(
                    member,
                    ByDimension::Same(LeafInput {
                        slot_type: leaf.in_form(crate::Form::List),
                        encodings: AcceptedEncodings::Any,
                        storage: None,
                        same_encoding_as: None,
                        domain: None,
                        options: OptionId::normalized_distinct(
                            options.iter().map(|option| option.as_string.as_str()),
                            &[],
                        ),
                        code_encoding: None,
                        read_point: ReadPoint::ItsPoint,
                    }),
                )
            })
            .collect();
        Ok(InputSlotContract::bundle(
            id,
            BundleContract::new(members, true)?.named(*self),
        ))
    }
}

/// Rows written by hand, each its cells by column - those it leaves out hold their column's
/// default: a Table input's declared default (`[{position: 0, value: 1}, {position: 1, value:
/// 0}]`), which an unwired one starts as.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct TableRows {
    pub rows: Vec<BTreeMap<SlotId, Value>>,
}

impl TableRows {
    /// `written`, a list of rows each an object of cells by column id, read as the columns of
    /// `table` hold them. A user error naming the row on a column it lacks, or a cell that is no
    /// value of its column.
    pub fn read(table: &NamedTable, written: &serde_json::Value) -> Result<Self> {
        let serde_json::Value::Array(written_rows) = written else {
            return Err(user_error!("a Table's rows written as {written}")
                .fix("write them as a list of rows, each an object of cells by column: `[{position: 0, value: 1}]`"));
        };
        let columns = table.columns()?;
        let rows = (written_rows.iter().enumerate())
            .map(|(index, row)| {
                let in_row = || format!("in the row {}", index + 1);
                let serde_json::Value::Object(cells) = row else {
                    return Err(user_error!("a row written as {row}").fix(
                        "write it as an object of cells by column: `{position: 0, value: 1}`",
                    ))
                    .with_context(in_row);
                };
                cells
                    .iter()
                    .map(|(column, payload)| {
                        let (id, leaf, options) = (columns.iter())
                            .find(|(id, _, _)| id.as_str() == column)
                            .ok_or_else(|| {
                                let known = (columns.iter())
                                    .map(|(id, _, _)| format!("`{id}`"))
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                user_error!("a {} has no column `{column}`", table.label())
                                    .fix(format!("name one of its columns: {known}"))
                            })?;
                        Ok((id.clone(), cell_value(leaf, options, payload)?))
                    })
                    .collect::<Result<BTreeMap<_, _>>>()
                    .with_context(in_row)
            })
            .collect::<Result<_>>()?;
        Ok(Self { rows })
    }
}

/// `payload` as a value of a column of `leaf`, an Enum's an option of `options` named by its id.
fn cell_value(
    leaf: &LeafType,
    options: &[EnumOption],
    payload: &serde_json::Value,
) -> Result<Value> {
    if *leaf.value_type() != ValueType::Enum {
        return Value::from_payload(*leaf.value_type(), payload);
    }
    let serde_json::Value::String(name) = payload else {
        return Err(user_error!("an option written as {payload}").fix("name it by its id"));
    };
    let option = (options.iter())
        .find(|option| {
            option.as_string == *name
                || OptionId::normalized_from(&option.as_string).as_str() == name
        })
        .ok_or_else(|| {
            let known = (options.iter())
                .map(|option| format!("`{}`", option.as_string))
                .collect::<Vec<_>>()
                .join(", ");
            user_error!("`{name}` is no option").fix(format!("name one of {known}"))
        })?;
    Ok(Value::Enum(EnumValue::from_option(option)))
}

impl SlotType {
    /// The named Table it is (`KeyframeTable<Color>`), if any.
    pub fn named_table(&self) -> Option<NamedTable> {
        match self {
            SlotType::Bundle { bundle, .. } => bundle.name(),
            SlotType::Leaf(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_key_has_no_handles_and_a_number_key_has_both() {
        let ids = |value_type| {
            (NamedTable::KeyframeTable(value_type)
                .columns()
                .unwrap()
                .into_iter())
            .map(|(id, _, _)| id.as_str().to_owned())
            .collect::<Vec<_>>()
        };
        assert!(!ids(ValueType::Color).contains(&KeyframeTable::LEFT_HANDLE.to_owned()));
        assert!(ids(ValueType::Number).contains(&KeyframeTable::LEFT_HANDLE.to_owned()));
        assert!(ids(ValueType::Number).contains(&KeyframeTable::RIGHT_HANDLE.to_owned()));
    }

    #[test]
    fn a_colour_key_cannot_be_bezier() {
        let options = Interpolation::options_of(ValueType::Color);
        assert!(!options.contains(&Interpolation::Bezier.option()));
    }

    #[test]
    fn rows_are_read_by_column_and_refuse_an_unknown_one() {
        let table = NamedTable::KeyframeTable(ValueType::Number);
        let rows = TableRows::read(
            &table,
            &serde_json::json!([{"position": 0, "value": 1, "interpolation": "Bezier"}, {"position": 1}]),
        )
        .unwrap();
        assert_eq!(rows.rows.len(), 2);
        assert!(
            TableRows::read(&table, &serde_json::json!([{"time": 0}])).is_err(),
            "no column `time`"
        );
        assert!(
            TableRows::read(
                &NamedTable::KeyframeTable(ValueType::Color),
                &serde_json::json!([{"interpolation": "Bezier"}])
            )
            .is_err(),
            "a colour key is never Bezier"
        );
    }

    #[test]
    fn a_keyframe_table_is_a_table_named_after_its_parameter() {
        let slot_type = NamedTable::KeyframeTable(ValueType::Color)
            .slot_type()
            .unwrap();
        assert_eq!(
            slot_type.named_table(),
            Some(NamedTable::KeyframeTable(ValueType::Color))
        );
        assert!(slot_type.as_table().is_some());
    }
}
