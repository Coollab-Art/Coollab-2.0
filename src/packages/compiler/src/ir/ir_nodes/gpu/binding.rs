use crate::pin::{InputPin, IntoOutputPin, TypedAtConstruction};
use runtime::operations::prelude::*;
use slots::{AcceptedEncodings, Stored};
use std::collections::BTreeSet;

/// One resource a pass binds. The pin takes any producer; codegen checks its
/// data type, and how the shader accesses it, against the binding the
/// pipeline's layout declares there.
#[derive(Debug, Clone)]
pub struct BindingSlot {
    /// The shader's name for the binding. Its pin is named `binding.<name>`,
    /// so a binding never shadows one of the pass's own pins.
    pub name: String,
    pub location: BindingLocation,
    pub access: BindingAccess,
    pub resource: InputPin<TypedAtConstruction>,
    pub sampling: TextureSampling,
    /// What a storage binding holds; `None` for any other binding.
    pub storage: Option<StorageContent>,
    /// Where the count of a written buffer's elements is: a `Count` binding
    /// of the same pass, written - the shader appending through it - or read
    /// (`HirAllInOneComputePass::buffer_counted_by`). `None` keeps the
    /// buffer's length.
    pub counted_by: Option<BindingLocation>,
    /// For a written count, the storage buffer binding of the same pass whose
    /// capacity bounds it (`HirAllInOneComputePass::count_bounded_by`).
    pub bounded_by: Option<BindingLocation>,
    /// Whether the shader reads its `arrayLength`, for a storage array.
    pub length_read: bool,
}

/// What a storage binding holds, as its shader declares it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageContent {
    /// An array of elements stored this way: a column.
    Elements(Stored),
    /// A `u32`, or an `atomic<u32>` a shader appends through: a count.
    Count,
    /// An `array<u32>` of a Table's rows packed as a layout says (`HirPackTable`), which only
    /// that layout's accessors read: what its reflected type cannot tell from a column of
    /// integers (`ShaderInterface::declare_packed_rows`, `323-Keyframes.md`).
    PackedRows,
}

/// How a pass's shader reads a binding's levels: what decides whether the
/// image bound there gets a mip chain (`place_mip_chains`,
/// `240-Mipmaps Where Read.md`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextureSampling {
    /// Never given a mip chain: not a color texture the shader samples.
    Ignored,
    /// A texture read at level 0 only.
    LevelZero,
    /// A texture sampled at a level that may be above 0 through these
    /// samplers, by their binding names: its levels are read when one's mode
    /// lets them through.
    AboveLevelZeroThrough(BTreeSet<String>),
    /// A texture whose levels are read whatever the sampler: by a load or a
    /// query naming a level, or through a sampler the shader leaves unnamed.
    AboveLevelZero,
}

impl TextureSampling {
    /// Adds what another stage declaring the same binding reads of it.
    pub(crate) fn merge(&mut self, other: TextureSampling) {
        match (&mut *self, other) {
            (TextureSampling::AboveLevelZero, _) => {}
            (_, TextureSampling::AboveLevelZero) => *self = TextureSampling::AboveLevelZero,
            (
                TextureSampling::AboveLevelZeroThrough(samplers),
                TextureSampling::AboveLevelZeroThrough(more),
            ) => samplers.extend(more),
            (_, TextureSampling::AboveLevelZeroThrough(more)) => {
                *self = TextureSampling::AboveLevelZeroThrough(more);
            }
            (_, TextureSampling::LevelZero | TextureSampling::Ignored) => {}
        }
    }
}

pub(crate) fn binding_slot(
    name: impl Into<String>,
    location: BindingLocation,
    access: BindingAccess,
    sampling: TextureSampling,
    storage: Option<StorageContent>,
    producer: impl IntoOutputPin,
) -> BindingSlot {
    let name = name.into();
    BindingSlot {
        // What a pass samples accepts what its builder declares
        // (`TextureReads`); what it writes, it writes in whatever encoding
        // the resource holds.
        resource: InputPin::new_connected(
            format!("binding.{name}"),
            producer,
            AcceptedEncodings::Any,
        ),
        name,
        location,
        access,
        sampling,
        storage,
        counted_by: None,
        bounded_by: None,
        length_read: false,
    }
}
