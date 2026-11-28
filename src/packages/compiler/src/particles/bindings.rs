use crate::gpu_helpers::{DtnAllInOneComputePass, UniformFields};
use crate::pin::{InputPinGroup, OutputPin, TypedAtConstruction};
use crate::shader_interface::shader_layout_of;
use runtime::operations::prelude::DataType;
use slots::{AngleUnit, Encoding, FloatWidth, SlotType, TimeEncoding, TypeKind};
use utils::Result;

/// The resources a generated shader declares, all in group 0, each at the binding after the one
/// declared before it. Their numbers mean nothing beyond that: a pass binds a resource by its name.
#[derive(Default)]
pub(super) struct Bindings {
    wgsl: String,
    next: u32,
}

/// How a shader accesses a storage buffer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Access {
    Read,
    ReadWrite,
}

impl Bindings {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn uniform(&mut self, name: &str, ty: &str) {
        self.declare("var<uniform>", name, ty);
    }

    /// A storage buffer `name` of `ty`, a whole type: `array<u32>`, `atomic<u32>`.
    pub fn storage(&mut self, access: Access, name: &str, ty: &str) {
        let access = match access {
            Access::Read => "read",
            Access::ReadWrite => "read_write",
        };
        self.declare(&format!("var<storage, {access}>"), name, ty);
    }

    /// `storage`, for an array of `element`s.
    pub fn array(&mut self, access: Access, name: &str, element: &str) {
        self.storage(access, name, &format!("array<{element}>"));
    }

    pub fn texture(&mut self, name: &str, ty: &str) {
        self.declare("var", name, ty);
    }

    /// The declarations, in the order they were made.
    pub fn wgsl(&self) -> &str {
        &self.wgsl
    }

    fn declare(&mut self, var: &str, name: &str, ty: &str) {
        self.wgsl += &format!("@group(0) @binding({}) {var} {name}: {ty};\n", self.next);
        self.next += 1;
    }
}

/// Declares each storage array of `elements` whose numbers mean more than its WGSL type says (a
/// colour's space, a duration's unit) as holding that encoding, so what is bound into it is
/// converted into it (`UniformFields::declare_storage_element`).
pub(super) fn declare_elements<'a>(
    pass: &mut DtnAllInOneComputePass,
    elements: impl IntoIterator<Item = (&'a str, Encoding)>,
) -> Result<()> {
    for (name, element) in elements {
        if shader_layout_of(&element) != Some(element) {
            pass.declare_storage_element(name, element)?;
        }
    }
    Ok(())
}

/// Connects the storage array `name` of `pass` to the column `buffer`, declared as holding
/// `element` - or, for a column of numbers where `element` is what a number stands for (an
/// opacity, a duration in seconds, a 2D rotation in radians: a CSV's columns), as numbers, read as
/// they are (`column_read_encoding`).
pub(super) fn connect_array(
    pass: &mut DtnAllInOneComputePass,
    name: &str,
    element: Encoding,
    buffer: OutputPin<TypedAtConstruction>,
) -> Result<()> {
    let column = match buffer.data_type() {
        DataType::Slot(slot_type) => slot_type.column_type().cloned(),
        DataType::Plumbing { .. } | DataType::AnyImage { .. } => None,
    };
    match column {
        Some(column) if column.kind() == &TypeKind::Number && is_a_number(&element) => {
            pass.declare_storage_element(name, Encoding::Number(FloatWidth::F32))?;
        }
        // A colour without alpha, which gains one of 1 where it is bound.
        Some(column) if column.kind() == &element.kind() && !column.wrappers().with_alpha => {
            pass.declare_storage_column(name, element, SlotType::Simple(column))?;
        }
        _ => pass.declare_storage_element(name, element)?,
    }
    pass.input_pin(name)?.connect(buffer)
}

/// Whether a number stands for a value of `encoding` as it holds it, in its unit.
pub(super) fn is_a_number(encoding: &Encoding) -> bool {
    matches!(
        encoding,
        Encoding::Normalized(_)
            | Encoding::Duration(TimeEncoding::Seconds(_))
            | Encoding::Rotation2D {
                unit: AngleUnit::Radians,
                ..
            }
    )
}
