//! A Table a ValueFunction reads, packed into one storage buffer of 32-bit words (`HirPackTable`) -
//! one binding per Table, not per column, for a shader stage's small budget of storage buffers -
//! typed as packed rows (`DataType::PACKED_ROWS`), never a column, by the pass binding it, so only
//! the Table crosses a call; and read by its code through accessors generated from its members: `keys_count()` and
//! `keys_<member>(i)` for a Table input `keys`, as an input of a single value is read as `x()`;
//! for a Table packed sorted, `keys_segment(x)`; and each option of an Enum member as a constant
//! (`keys_LINEAR`).

use crate::gpu_helpers::option_constants_wgsl;
use crate::uniform_field::shader_type_of_code;
use runtime::gpu::shader_type::ShaderType;
use slots::prelude::EnumOption;
use slots::{CodeEncoding, DeclaredEncoding, KeyframeTable, NamedTable, SlotId, Table, ValueType};
use utils::{OptionExt, Result, ResultExt, internal_error, unsupported_error};

/// How the rows of a Table are packed: its row count, then each row's members one after the other,
/// each in the encoding its reader's code declares (`RowLayout::of_named`: an option as
/// its number).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RowLayout {
    /// The Table packed.
    pub(crate) table: Table,
    /// Each member, in order.
    pub(crate) members: Vec<RowMember>,
    /// The index in `members` of the member its rows are packed sorted by, stably: a
    /// KeyframeTable's `position`, a number, which its code finds a row by (`segment`).
    sorted_by: Option<usize>,
}

/// A member of a Table, as its rows are packed.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct RowMember {
    pub(crate) id: SlotId,
    /// What its code reads it in, and so what it is packed in: a colour in a space known only at
    /// runtime packed again into it each time it changes (`OpPackRows::space`), so its accessor
    /// converts nothing.
    pub(crate) encoding: CodeEncoding,
    /// An Enum's options, each a constant its code compares the member with; none for any other
    /// ValueType.
    pub(crate) options: Vec<EnumOption>,
}

impl RowLayout {
    /// The layout of the Table `named` names, read by code declaring `declared` beside its type:
    /// each of its columns in the encoding the code reads it in - `declared`, for a column of an
    /// encoding choice (a KeyframeTable's colour value, `space` and `alpha`), its ValueType's own
    /// otherwise, an option as its number - its rows sorted as its code expects them. A user error
    /// naming what a column of an encoding choice lacks.
    pub fn of_named(named: &NamedTable, declared: &DeclaredEncoding) -> Result<Self> {
        let table = (named.slot_type()?.as_table())
            .with_internal_context(|| format!("the {} is no Table", named.label()))?;
        let members: Vec<_> = (named.columns()?.into_iter())
            .map(|(id, leaf, options)| {
                let read_as = if leaf.value_type().has_encoding_choice() {
                    declared.clone()
                } else {
                    DeclaredEncoding::default()
                };
                let encoding =
                    (read_as.code_encoding(&leaf)).with_context(|| format!("its column `{id}`"))?;
                Ok(RowMember {
                    id,
                    encoding,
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
        if let Some(sorted) = sorted_by.and_then(|index| members.get(index))
            && sorted.encoding.value_type() != ValueType::Number
        {
            return Err(unsupported_error!(
                "a Table packed sorted by a {}",
                sorted.encoding.value_type().label()
            ));
        }
        Ok(Self {
            table,
            members,
            sorted_by,
        })
    }

    /// The layout of `table`, read by code built with it rather than declared by a user (an audio
    /// analysis's levels): each of its columns in its ValueType's own encoding, its rows in their
    /// order. An error for a column of an encoding choice, which that encoding does not decide.
    pub fn of_columns(table: Table) -> Result<Self> {
        let members = (table.columns())
            .map(|column| {
                let leaf = (column.slot_type.column_type())
                    .with_internal_context(|| format!("the column `{}` is no buffer", column.id))?;
                let encoding = (DeclaredEncoding::default().code_encoding(leaf))
                    .with_context(|| format!("its column `{}`", column.id))?;
                Ok(RowMember {
                    id: column.id.clone(),
                    encoding,
                    options: Vec::new(),
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            table,
            members,
            sorted_by: None,
        })
    }

    pub fn table(&self) -> &Table {
        &self.table
    }

    /// The id of the member its rows are packed sorted by.
    pub(crate) fn sorted_member(&self) -> Option<&SlotId> {
        let index = self.sorted_by?;
        self.members.get(index).map(|member| &member.id)
    }

    /// Whether its code reads a member in a space known only at runtime, which its rows are packed
    /// in again each time it changes (`HirPackTable::space`).
    pub(crate) fn reads_a_runtime_space(&self) -> bool {
        (self.members.iter()).any(|member| member.encoding.fixed().is_none())
    }

    /// Its accessors over `rows`, an `array<u32>` it is packed into, each named after the Table
    /// input `table` and its WGSL: `<table>_count()`, a function per member of a row's index,
    /// `<table>_segment(x)` for a Table packed sorted, and the options of each Enum member as
    /// constants. An internal error on two of one name.
    pub(crate) fn accessors(&self, table: &str, rows: &str) -> Result<Vec<(String, String)>> {
        let name = |accessor: &str| format!("{table}_{accessor}");
        let count = name("count");
        let mut accessors = vec![(
            count.clone(),
            format!("fn {count}() -> u32 {{ return {rows}[0]; }}"),
        )];
        let mut stride = 0;
        let mut offsets = Vec::with_capacity(self.members.len());
        for member in &self.members {
            let shader_type = packed_type(&member.encoding)?;
            offsets.push((member, shader_type, stride));
            stride += shader_type.component_count();
        }
        for (member, shader_type, offset) in offsets {
            let accessor = name(member.id.as_str());
            let read = read_wgsl(shader_type, |component| {
                format!("{rows}[start + {component}u]")
            });
            let wgsl_type = shader_type.wgsl();
            accessors.push((
                accessor.clone(),
                format!(
                    "fn {accessor}(row: u32) -> {wgsl_type} {{ let start = 1u + row * {stride}u + {offset}u; return {read}; }}"
                ),
            ));
            let options =
                (member.options.iter()).map(|option| (option.as_string.as_str(), option.as_int));
            accessors.extend(option_constants_wgsl(table, wgsl_type, options));
        }
        if let Some(sorted) = self.sorted_member() {
            let segment = name("segment");
            let sorted = name(sorted.as_str());
            // The first row after `x`, by bisection, then the one before it.
            accessors.push((
                segment.clone(),
                format!(
                    "fn {segment}(x: f32) -> u32 {{ var after = 0u; var end = {count}(); while after < end {{ let middle = (after + end) / 2u; if {sorted}(middle) <= x {{ after = middle + 1u; }} else {{ end = middle; }} }} return max(after, 1u) - 1u; }}"
                ),
            ));
        }
        if let Some(name) = utils::first_duplicate(accessors.iter().map(|(name, _)| name)) {
            return Err(internal_error!("a Table's accessors name two `{name}`"));
        }
        Ok(accessors)
    }
}

/// The shader type a member of `encoding` is read as from the words it is packed into: an
/// unsupported error for one of several columns (a matrix).
fn packed_type(encoding: &CodeEncoding) -> Result<ShaderType> {
    let shader_type = shader_type_of_code(encoding)?;
    match shader_type {
        ShaderType::F32
        | ShaderType::I32
        | ShaderType::U32
        | ShaderType::Vec2F32
        | ShaderType::Vec3F32
        | ShaderType::Vec4F32
        | ShaderType::Vec2I32
        | ShaderType::Vec3I32
        | ShaderType::Vec4I32
        | ShaderType::Vec2U32
        | ShaderType::Vec3U32
        | ShaderType::Vec4U32 => Ok(shader_type),
        ShaderType::Mat3F32 | ShaderType::Mat4F32 => Err(unsupported_error!(
            "a Table's member read as a `{}`",
            shader_type.wgsl()
        )),
    }
}

/// The WGSL reading a `shader_type` out of the `u32` words `word` gives, by its component index:
/// as they are for one of `u32`s, `bitcast` otherwise.
fn read_wgsl(shader_type: ShaderType, word: impl Fn(usize) -> String) -> String {
    let words = (0..shader_type.component_count())
        .map(word)
        .collect::<Vec<_>>();
    let is_unsigned = matches!(
        shader_type,
        ShaderType::U32 | ShaderType::Vec2U32 | ShaderType::Vec3U32 | ShaderType::Vec4U32
    );
    let wgsl_type = shader_type.wgsl();
    match (&words[..], is_unsigned) {
        ([word], true) => word.clone(),
        ([word], false) => format!("bitcast<{wgsl_type}>({word})"),
        (words, true) => format!("{wgsl_type}({})", words.join(", ")),
        (words, false) => format!(
            "bitcast<{wgsl_type}>(vec{}<u32>({}))",
            words.len(),
            words.join(", ")
        ),
    }
}

#[cfg(test)]
mod tests;
