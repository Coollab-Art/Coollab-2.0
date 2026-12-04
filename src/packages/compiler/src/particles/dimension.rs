//! What differs in each [`Dimension`] a particle system lives in, each read from the one table of
//! the ValueType families' shader encodings (`slots::ValueTypeFamily::shader_encoding`).

use crate::uniform_field::wgsl_type_of;
pub use slots::Dimension;
use slots::{Encoding, ValueTypeFamily};
use utils::Result;

pub(super) fn vector_encoding(dimension: Dimension) -> Encoding {
    ValueTypeFamily::Vector.shader_encoding(dimension)
}

/// The WGSL type of a vector of `dimension`, as a kernel's own code writes it: the code of a
/// rule names it by its family instead (`compiler::family_aliases_wgsl`).
pub(super) fn vector_wgsl_type(dimension: Dimension) -> Result<&'static str> {
    wgsl_type_of(&vector_encoding(dimension))
}

pub(super) fn rotation_encoding(dimension: Dimension) -> Encoding {
    ValueTypeFamily::Rotation.shader_encoding(dimension)
}
