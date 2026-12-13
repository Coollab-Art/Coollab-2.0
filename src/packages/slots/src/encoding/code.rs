use super::{AlphaEncoding, ColorSpaceId, Encoding};
use crate::{Form, LeafType, ValueType};
use serde::{Deserialize, Serialize};
use strum::IntoEnumIterator;

/// The encoding code holds a value in: known when compiling, or a colour whose space an Enum input
/// of its code names (`space: {input: "space"}`), known only at runtime - changing it never
/// recompiles. Its alpha is always known, as the code's WGSL type depends on it. See
/// `335-Colour Spaces.md`.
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

    /// The encoding when fixed, else linear sRGB at its alpha: a known encoding to convert a
    /// colour in a space known only at runtime into, before what is written for known encodings
    /// reads it.
    pub fn fixed_or_linear(&self) -> Encoding {
        match self {
            CodeEncoding::Fixed(encoding) => *encoding,
            CodeEncoding::ColorSpaceAtRuntime { alpha } => Encoding::linear_color(*alpha),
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

    /// It, a colour premultiplied: what a colour carrying on the alpha of a subject it was
    /// computed from is held in (`slots::AppliedInput::forwarded_alpha`), in its own space. As it
    /// is for any other ValueType.
    pub fn with_forwarded_alpha(self) -> Self {
        let premultiplied = AlphaEncoding::Premultiplied;
        match self {
            CodeEncoding::Fixed(Encoding::Color { space, .. }) => CodeEncoding::Fixed(Encoding::Color {
                space,
                alpha: premultiplied,
            }),
            CodeEncoding::Fixed(Encoding::Radiance { unit, .. }) => {
                CodeEncoding::Fixed(Encoding::Radiance {
                    unit,
                    alpha: premultiplied,
                })
            }
            CodeEncoding::ColorSpaceAtRuntime { .. } => CodeEncoding::ColorSpaceAtRuntime {
                alpha: premultiplied,
            },
            CodeEncoding::Fixed(_) => self,
        }
    }

    /// Values of its ValueType in `form`, with alpha where it holds one: the type of what code
    /// holding values in it computes, whichever encoding it is at runtime.
    pub fn leaf_type(&self, form: Form) -> LeafType {
        LeafType::of(self.value_type(), form).with_alpha_if(self.has_alpha())
    }

    /// The encoding it is in when the input naming its space holds the option numbered `number`:
    /// itself when fixed; `None` for a number of no option.
    pub fn in_option(&self, number: i64) -> Option<Encoding> {
        match self {
            CodeEncoding::Fixed(encoding) => Some(*encoding),
            CodeEncoding::ColorSpaceAtRuntime { .. } => self
                .possible_encodings()
                .get(usize::try_from(number).ok()?)
                .copied(),
        }
    }

    /// Each encoding it may be at runtime, in the order of the `ColorSpace` Enum's options
    /// (`ColorSpaceId::iter`), whose number an input naming its space holds: itself alone when
    /// fixed.
    pub fn possible_encodings(&self) -> Vec<Encoding> {
        match self {
            CodeEncoding::Fixed(encoding) => vec![*encoding],
            CodeEncoding::ColorSpaceAtRuntime { alpha } => ColorSpaceId::iter()
                .map(|space| Encoding::color(space.overshooting(), *alpha))
                .collect(),
        }
    }
}

impl From<Encoding> for CodeEncoding {
    fn from(encoding: Encoding) -> Self {
        CodeEncoding::Fixed(encoding)
    }
}
