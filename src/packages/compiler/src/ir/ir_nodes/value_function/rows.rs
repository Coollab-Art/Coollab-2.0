//! A Table a ValueFunction reads, packed into one storage buffer of floats (`HirPackRows`) - one
//! binding per Table, not per column, for a shader stage's small budget of storage buffers - and
//! read by its code through accessors generated from its members: `keys_count()` and
//! `keys_<member>(i)` for a Table input `keys`, as an input of a single value is read as `x()`.

use crate::uniform_field::wgsl_type_of;
use slots::{Encoding, KeyframeTable, NamedTable, SlotId, Table, keyframe_member_shader_encoding};
use utils::{OptionExt, Result, unsupported_error};

/// How the rows of a Table are packed: its row count, then each row's members one after the other,
/// each in the encoding a shader reads it in (`slots::keyframe_member_shader_encoding`: an option
/// as its index).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RowLayout {
    /// The Table packed.
    pub table: Table,
    /// Each member, in order, and its encoding.
    pub members: Vec<(SlotId, Encoding)>,
    /// The index in `members` of the member its rows are packed sorted by, stably: a
    /// KeyframeTable's `position`, which its code binary-searches.
    pub sorted_by: Option<usize>,
}

impl RowLayout {
    /// The layout of the Table `named` names: each of its columns in the encoding a shader reads
    /// it in.
    pub fn of_named(named: &NamedTable) -> Result<Self> {
        let table = (named.slot_type()?.as_table())
            .with_internal_context(|| format!("the {} is no Table", named.label()))?;
        let members: Vec<_> = (named.columns()?.into_iter())
            .map(|(id, leaf, _)| Ok((id, keyframe_member_shader_encoding(&leaf)?)))
            .collect::<Result<_>>()?;
        let sorted_by = match named {
            NamedTable::KeyframeTable(_) => Some(
                (members.iter())
                    .position(|(id, _): &(SlotId, Encoding)| id.as_str() == KeyframeTable::POSITION)
                    .internal_context("a KeyframeTable has no position")?,
            ),
        };
        Ok(Self {
            table,
            members,
            sorted_by,
        })
    }

    /// The encodings of its members, in order, as `runtime::OpPackRows` writes them.
    pub fn encodings(&self) -> Vec<Encoding> {
        self.members.iter().map(|(_, encoding)| *encoding).collect()
    }

    /// The WGSL of its accessors over `rows`, an `array<f32>` it is packed into: `count()`, and a
    /// function per member, named after it, of a row's index.
    pub(crate) fn accessors_wgsl(&self, rows: &str) -> Result<String> {
        let mut offsets = Vec::with_capacity(self.members.len());
        let mut stride = 0;
        for (id, encoding) in &self.members {
            let wgsl_type = wgsl_type_of(encoding)?;
            offsets.push((id, wgsl_type, stride));
            stride += components_of(wgsl_type)?;
        }
        let mut wgsl = format!("fn count() -> u32 {{ return u32({rows}[0]); }}\n");
        for (id, wgsl_type, offset) in offsets {
            let count = components_of(wgsl_type)?;
            let components = (0..count)
                .map(|component| format!("{rows}[start + {component}u]"))
                .collect::<Vec<_>>()
                .join(", ");
            wgsl += &format!(
                "fn {id}(row: u32) -> {wgsl_type} {{ let start = 1u + row * {stride}u + {offset}u; return {wgsl_type}({components}); }}\n"
            );
        }
        Ok(wgsl)
    }

    /// The names of its accessors, `count` and each member's.
    pub(crate) fn accessor_names(&self) -> impl Iterator<Item = &str> {
        std::iter::once("count").chain(self.members.iter().map(|(id, _)| id.as_str()))
    }
}

/// The name a ValueFunction's code calls the accessor `accessor` of its Table input `table` by:
/// `keys_count`, `keys_position`.
pub(crate) fn accessor_name(table: &str, accessor: &str) -> String {
    format!("{table}_{accessor}")
}

/// How many floats a value of `wgsl_type` is.
fn components_of(wgsl_type: &str) -> Result<u32> {
    match wgsl_type {
        "f32" => Ok(1),
        "vec2<f32>" => Ok(2),
        "vec3<f32>" => Ok(3),
        "vec4<f32>" => Ok(4),
        other => Err(unsupported_error!("a Table's member read as a `{other}`")),
    }
}
