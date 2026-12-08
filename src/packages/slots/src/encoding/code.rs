use super::{AlphaEncoding, ColorSpace, ColorSpaceId, Encoding};
use crate::{Form, LeafType, ValueType};
use serde::{Deserialize, Serialize};
use strum::IntoEnumIterator;

/// The encoding code holds a value in: known when compiling, or a colour whose space an Enum input
/// of its code names (`space: {input: "space"}`), known only at runtime - changing it never
/// recompiles. Its alpha is always known, as the code's WGSL type depends on it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum CodeEncoding {
    Fixed(Encoding),
    /// A `Color` with `alpha` - premultiplied, or none - in the space its input names.
    ColorSpaceAtRuntime {
        alpha: AlphaEncoding,
    },
}

impl CodeEncoding {
    pub fn value_type(&self) -> ValueType {
        match self {
            CodeEncoding::Fixed(encoding) => encoding.value_type(),
            CodeEncoding::ColorSpaceAtRuntime { .. } => ValueType::Color,
        }
    }

    /// The encoding, when known when compiling.
    pub fn fixed(&self) -> Option<Encoding> {
        match self {
            CodeEncoding::Fixed(encoding) => Some(*encoding),
            CodeEncoding::ColorSpaceAtRuntime { .. } => None,
        }
    }

    pub fn alpha(&self) -> Option<AlphaEncoding> {
        match self {
            CodeEncoding::Fixed(encoding) => encoding.alpha(),
            CodeEncoding::ColorSpaceAtRuntime { alpha } => Some(*alpha),
        }
    }

    pub fn has_alpha(&self) -> bool {
        self.alpha().is_some_and(AlphaEncoding::has_alpha)
    }

    /// Values of its ValueType in `form`, with alpha where it holds one: the type of what code
    /// holding values in it computes, whichever encoding it is at runtime.
    pub fn leaf_type(&self, form: Form) -> LeafType {
        LeafType::of(self.value_type(), form).with_alpha_if(self.has_alpha())
    }

    /// What a value held in it is carried in before its space is known - an image sampled, a
    /// value written into a uniform, a Table's cells packed, a bake - converted from it into the
    /// space at runtime: Oklab, where the code it feeds is read by default, so that conversion
    /// is none. Itself when fixed.
    pub fn in_transit(&self) -> Encoding {
        match self {
            CodeEncoding::Fixed(encoding) => *encoding,
            CodeEncoding::ColorSpaceAtRuntime { alpha } => Encoding::color(TRANSIT_SPACE, *alpha),
        }
    }

    /// Each encoding it may be at runtime, in the order of the `ColorSpace` Enum's options
    /// (`ColorSpaceId::iter`), whose number an input naming its space holds: itself alone when
    /// fixed.
    pub fn possible(&self) -> Vec<Encoding> {
        match self {
            CodeEncoding::Fixed(encoding) => vec![*encoding],
            CodeEncoding::ColorSpaceAtRuntime { alpha } => ColorSpaceId::iter()
                .map(|space| Encoding::color(space.overshooting(), *alpha))
                .collect(),
        }
    }
}

/// The space [`CodeEncoding::in_transit`] carries a colour in.
const TRANSIT_SPACE: ColorSpace = ColorSpace::Oklab;

impl From<Encoding> for CodeEncoding {
    fn from(encoding: Encoding) -> Self {
        CodeEncoding::Fixed(encoding)
    }
}
