//! A Table a ValueFunction reads, packed into one storage buffer of floats (`HirPackRows`) - one
//! binding per Table, not per column, for a shader stage's small budget of storage buffers - and
//! read by its code through accessors generated from its members: `keys_count()` and
//! `keys_<member>(i)` for a Table input `keys`, as an input of a single value is read as `x()`;
//! for a Table packed sorted, `keys_segment(x)`; and each option of an Enum member as a constant
//! (`keys_LINEAR`).

use crate::uniform_field::shader_type_of;
use runtime::gpu::shader_type::ShaderType;
use slots::prelude::EnumOption;
use slots::{
    Encoding, KeyframeTable, NamedTable, OptionId, SlotId, Table, ValueType,
    table_member_shader_encoding,
};
use std::fmt::Write;
use utils::{OptionExt, Result, internal_error, unsupported_error};

/// How the rows of a Table are packed: its row count, then each row's members one after the other,
/// each in the encoding a shader reads it in (`slots::table_member_shader_encoding`: an option
/// as its number).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RowLayout {
    /// The Table packed.
    pub table: Table,
    /// Each member, in order.
    pub members: Vec<RowMember>,
    /// The index in `members` of the member its rows are packed sorted by, stably: a
    /// KeyframeTable's `position`, which its code finds a row by (`segment`).
    pub sorted_by: Option<usize>,
}

/// A member of a Table, as its rows are packed.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RowMember {
    pub id: SlotId,
    pub encoding: Encoding,
    /// An Enum's options, each a constant its code compares the member with; none for any other
    /// ValueType.
    pub options: Vec<EnumOption>,
}

/// The accessor of a Table packed sorted finding the row a value falls in.
const SEGMENT: &str = "segment";

impl RowLayout {
    /// The layout of the Table `named` names: each of its columns in the encoding a shader reads
    /// it in.
    pub fn of_named(named: &NamedTable) -> Result<Self> {
        let table = (named.slot_type()?.as_table())
            .with_internal_context(|| format!("the {} is no Table", named.label()))?;
        let members: Vec<_> = (named.columns()?.into_iter())
            .map(|(id, leaf, options)| {
                Ok(RowMember {
                    id,
                    encoding: table_member_shader_encoding(&leaf)?,
                    options,
                })
            })
            .collect::<Result<_>>()?;
        let sorted_by = match named {
            NamedTable::KeyframeTable(_) => Some(
                (members.iter())
                    .position(|member| member.id.as_str() == KeyframeTable::POSITION)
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
        (self.members.iter())
            .map(|member| member.encoding)
            .collect()
    }

    /// The WGSL of its accessors over `rows`, an `array<f32>` it is packed into: `count()`, a
    /// function per member, named after it, of a row's index, `segment(x)` for a Table packed
    /// sorted, and the options of each Enum member as constants.
    pub(crate) fn accessors_wgsl(&self, rows: &str) -> Result<String> {
        let mut wgsl = format!("fn count() -> u32 {{ return u32({rows}[0]); }}\n");
        let mut stride = 0;
        let mut offsets = Vec::with_capacity(self.members.len());
        for member in &self.members {
            let shader_type = packed_type(&member.encoding)?;
            offsets.push((member, shader_type, stride));
            stride += shader_type.component_count();
        }
        for (member, shader_type, offset) in &offsets {
            let components = (0..shader_type.component_count())
                .map(|component| format!("{rows}[start + {component}u]"))
                .collect::<Vec<_>>()
                .join(", ");
            let wgsl_type = shader_type.wgsl();
            writeln!(
                wgsl,
                "fn {}(row: u32) -> {wgsl_type} {{ let start = 1u + row * {stride}u + {offset}u; return {wgsl_type}({components}); }}",
                member.id
            )?;
            for (name, option) in member.option_constants() {
                writeln!(
                    wgsl,
                    "const {name}: {wgsl_type} = {wgsl_type}({});",
                    option.as_int
                )?;
            }
        }
        if let Some(sorted) = self.sorted_member()? {
            // The first row after `x`, by bisection, then the one before it.
            writeln!(
                wgsl,
                "fn {SEGMENT}(x: f32) -> u32 {{ var after = 0u; var end = count(); while after < end {{ let middle = (after + end) / 2u; if {sorted}(middle) <= x {{ after = middle + 1u; }} else {{ end = middle; }} }} return max(after, 1u) - 1u; }}"
            )?;
        }
        Ok(wgsl)
    }

    /// The names of its accessors: `count`, each member's, `segment` for a Table packed sorted,
    /// and each Enum member's options'. An internal error on two of one name.
    pub(crate) fn accessor_names(&self) -> Result<Vec<String>> {
        let mut names = vec!["count".to_owned()];
        names.extend(self.members.iter().map(|member| member.id.to_string()));
        if self.sorted_member()?.is_some() {
            names.push(SEGMENT.to_owned());
        }
        names.extend(
            (self.members.iter())
                .flat_map(RowMember::option_constants)
                .map(|(name, _)| name),
        );
        if let Some(name) = utils::first_duplicate(names.iter()) {
            return Err(internal_error!("a Table's accessors name two `{name}`"));
        }
        Ok(names)
    }

    /// The id of the member it is packed sorted by: a single number, which `segment` compares.
    fn sorted_member(&self) -> Result<Option<&SlotId>> {
        let Some(index) = self.sorted_by else {
            return Ok(None);
        };
        let member = (self.members.get(index))
            .with_internal_context(|| format!("a Table sorted by its member {index}, of none"))?;
        if member.encoding.value_type() != ValueType::Number {
            return Err(unsupported_error!(
                "a Table packed sorted by a {}",
                member.encoding.value_type().label()
            ));
        }
        Ok(Some(&member.id))
    }
}

impl RowMember {
    /// The constant each of its options is read as, named after the option in uppercase
    /// (`LINEAR`), and the option.
    fn option_constants(&self) -> impl Iterator<Item = (String, &EnumOption)> {
        (self.options.iter()).map(|option| {
            let name = OptionId::normalized_from(&option.as_string)
                .as_str()
                .to_uppercase();
            (name, option)
        })
    }
}

/// The shader type a member of `encoding` is read as from the floats it is packed into: an
/// unsupported error for one of no float, or of several columns (a matrix).
fn packed_type(encoding: &Encoding) -> Result<ShaderType> {
    let shader_type = shader_type_of(encoding)?;
    match shader_type {
        ShaderType::F32 | ShaderType::Vec2F32 | ShaderType::Vec3F32 | ShaderType::Vec4F32 => {
            Ok(shader_type)
        }
        ShaderType::I32
        | ShaderType::U32
        | ShaderType::Vec2I32
        | ShaderType::Vec3I32
        | ShaderType::Vec4I32
        | ShaderType::Vec2U32
        | ShaderType::Vec3U32
        | ShaderType::Vec4U32
        | ShaderType::Mat3F32
        | ShaderType::Mat4F32 => Err(unsupported_error!(
            "a Table's member read as a `{}`",
            shader_type.wgsl()
        )),
    }
}

/// The name a ValueFunction's code calls the accessor `accessor` of its Table input `table` by:
/// `keys_count`, `keys_position`, `keys_LINEAR`.
pub(crate) fn accessor_name(table: &str, accessor: &str) -> String {
    format!("{table}_{accessor}")
}

#[cfg(test)]
mod tests;
