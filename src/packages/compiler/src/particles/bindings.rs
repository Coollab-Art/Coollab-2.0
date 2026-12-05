use super::roles::read_encoding_of_column;
use crate::gpu_helpers::{HirAllInOneComputePass, UniformFields};
use crate::pin::{InputPinGroup, OutputPin, TypedAtConstruction};
use crate::shader_interface::shader_layout_of;
use slots::{Encoding, SlotType};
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

    /// A 2D texture of floats `name`.
    pub fn texture(&mut self, name: &str) {
        self.declare("var", name, "texture_2d<f32>");
    }

    pub fn sampler(&mut self, name: &str) {
        self.declare("var", name, "sampler");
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
    pass: &mut HirAllInOneComputePass,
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
pub(super) fn declare_and_connect_array(
    pass: &mut HirAllInOneComputePass,
    name: &str,
    element: Encoding,
    buffer: OutputPin<TypedAtConstruction>,
) -> Result<()> {
    let column = buffer
        .pin_type()
        .as_data_slot()
        .and_then(SlotType::column_type)
        .cloned();
    let read_as = column
        .as_ref()
        .and_then(|column| read_encoding_of_column(*column.value_type(), element))
        .unwrap_or(element);
    match column {
        // A colour without alpha, which gains one of 1 where it is bound.
        Some(column) if read_as == element && !column.wrappers().with_alpha => {
            let (interface, inputs) = pass.interface_and_inputs();
            interface.declare_storage_element(inputs, name, element, SlotType::Leaf(column))?;
        }
        _ => pass.declare_storage_element(name, read_as)?,
    }
    pass.input_pin(name)?.connect(buffer)
}
