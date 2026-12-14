use crate::ValueRange;
use serde::{Deserialize, Serialize};

/// A slot's meaning, regardless of its form (one value, a function of
/// parameters, a list) or how it is stored (its encoding).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize, strum::EnumIter)]
pub enum ValueType {
    Number,
    Integer,
    /// An index into a `List`: a whole number, never negative.
    Index,
    /// A percentage of a range ([`ValueType::percentage_range`]): 0% its start, 100% its end,
    /// rescaled into whatever range it drives (a fader's position, an opacity, a mix factor).
    /// Stored, read by code and written in a file as a fraction (0.9), shown in percent (90%).
    /// Not bounded: 120% is past the range's end.
    Percentage,
    /// A percentage of a range centred on 0: -100% its start, 100% its end (a joystick's axis,
    /// a bipolar LFO). Stored as a fraction too; not bounded either.
    SignedPercentage,
    /// How present something is, from 0 (absent) to 1 (fully there): what a drawn shape computes,
    /// a particle's opacity. Read as a colour it is white at that alpha, never a grey. Stored as a
    /// fraction and shown in percent, as a `Percentage`, its soft range [0, 1]; read as a `Number`
    /// as it is.
    Opacity,
    Bool,
    Text,
    RichText,
    Path,
    /// Its options are its slot's: they vary per slot, as a domain does
    /// (`InputSlotContract::options`).
    Enum,
    Event,
    /// Display-referred: 1 is the display's white. It may overshoot
    /// (additive accumulation, a feedback buffer). It differs from `Radiance`
    /// in meaning, not range: `271-Color and Radiance.md`.
    Color,
    /// Scene-referred, unbounded and linear (a renderer's, a camera's,
    /// an HDR file's): 1 is the reference white.
    Radiance,
    Angle,
    /// Like every position, displacement and size, in its dimension's one unit (`frame.rs`): 1
    /// is half the image's height in 2D, a meter in 3D.
    Length,
    /// The distance to a shape's edge, negative inside. No `Length`, which is a size: the two
    /// differ in meaning, not in range. Drawn into its coverage when read as a number, a length or
    /// a colour (`ValueTypeStep::Drawn`).
    SignedDistance,
    /// A point of the scene frame (`slots`'s `frame.rs`): the image's centre at the origin,
    /// `y` up, 1 half the image's height.
    Position2D,
    /// In meters, right-handed, `Z` up: the 2D frame is its ground plane seen from above.
    Position3D,
    Displacement2D,
    Displacement3D,
    Direction2D,
    Direction3D,
    Rotation2D,
    /// A unit quaternion (`Rotation3DValue`): an orientation in 3D space.
    Rotation3D,
    Frequency,
    /// A continuous extent, >= 0 on each axis.
    Size2D,
    /// An extent in whole texels, >= 1 on each axis.
    ImageSize,
    /// How an image is encoded (`Encoding`), as a value.
    ImageStorage,
    TimePoint,
    Duration,
    Date,
    Depth,
    RelativeDepth,
    // The vectors and matrices whose meaning is unknown: what a reflected
    // shader uniform is when nothing says more.
    Vector2,
    Vector3,
    Vector4,
    IntVector2,
    IntVector3,
    IntVector4,
    Matrix3,
    Matrix4,
}

impl ValueType {
    /// What the user reads it as: "Number", "Position 2D".
    pub fn label(&self) -> &'static str {
        match self {
            ValueType::Number => "Number",
            ValueType::Integer => "Integer",
            ValueType::Index => "Index",
            ValueType::Percentage => "Percentage",
            ValueType::SignedPercentage => "Signed Percentage",
            ValueType::Opacity => "Opacity",
            ValueType::Bool => "Bool",
            ValueType::Text => "Text",
            ValueType::RichText => "Rich Text",
            ValueType::Path => "Path",
            ValueType::Enum => "Enum",
            ValueType::Event => "Event",
            ValueType::Color => "Color",
            ValueType::Radiance => "Radiance",
            ValueType::Angle => "Angle",
            ValueType::Length => "Length",
            ValueType::SignedDistance => "Signed Distance",
            ValueType::Position2D => "Position 2D",
            ValueType::Position3D => "Position 3D",
            ValueType::Displacement2D => "Displacement 2D",
            ValueType::Displacement3D => "Displacement 3D",
            ValueType::Direction2D => "Direction 2D",
            ValueType::Direction3D => "Direction 3D",
            ValueType::Rotation2D => "Rotation 2D",
            ValueType::Rotation3D => "Rotation 3D",
            ValueType::Frequency => "Frequency",
            ValueType::Size2D => "Size 2D",
            ValueType::ImageSize => "Image Size",
            ValueType::ImageStorage => "Image Storage",
            ValueType::TimePoint => "Time Point",
            ValueType::Duration => "Duration",
            ValueType::Date => "Date",
            ValueType::Depth => "Depth",
            ValueType::RelativeDepth => "Relative Depth",
            ValueType::Vector2 => "Vector 2",
            ValueType::Vector3 => "Vector 3",
            ValueType::Vector4 => "Vector 4",
            ValueType::IntVector2 => "Integer Vector 2",
            ValueType::IntVector3 => "Integer Vector 3",
            ValueType::IntVector4 => "Integer Vector 4",
            ValueType::Matrix3 => "Matrix 3",
            ValueType::Matrix4 => "Matrix 4",
        }
    }

    /// What a saved document or a script names it by: "number",
    /// "position_2d". Stable, unlike [`Self::label`].
    pub fn id(&self) -> &'static str {
        match self {
            ValueType::Number => "number",
            ValueType::Integer => "integer",
            ValueType::Index => "index",
            ValueType::Percentage => "percentage",
            ValueType::SignedPercentage => "signed_percentage",
            ValueType::Opacity => "opacity",
            ValueType::Bool => "bool",
            ValueType::Text => "text",
            ValueType::RichText => "rich_text",
            ValueType::Path => "path",
            ValueType::Enum => "enum",
            ValueType::Event => "event",
            ValueType::Color => "color",
            ValueType::Radiance => "radiance",
            ValueType::Angle => "angle",
            ValueType::Length => "length",
            ValueType::SignedDistance => "signed_distance",
            ValueType::Position2D => "position_2d",
            ValueType::Position3D => "position_3d",
            ValueType::Displacement2D => "displacement_2d",
            ValueType::Displacement3D => "displacement_3d",
            ValueType::Direction2D => "direction_2d",
            ValueType::Direction3D => "direction_3d",
            ValueType::Rotation2D => "rotation_2d",
            ValueType::Rotation3D => "rotation_3d",
            ValueType::Frequency => "frequency",
            ValueType::Size2D => "size_2d",
            ValueType::ImageSize => "image_size",
            ValueType::ImageStorage => "image_storage",
            ValueType::TimePoint => "time_point",
            ValueType::Duration => "duration",
            ValueType::Date => "date",
            ValueType::Depth => "depth",
            ValueType::RelativeDepth => "relative_depth",
            ValueType::Vector2 => "vector_2",
            ValueType::Vector3 => "vector_3",
            ValueType::Vector4 => "vector_4",
            ValueType::IntVector2 => "integer_vector_2",
            ValueType::IntVector3 => "integer_vector_3",
            ValueType::IntVector4 => "integer_vector_4",
            ValueType::Matrix3 => "matrix_3",
            ValueType::Matrix4 => "matrix_4",
        }
    }

    /// The ValueTypes with a [`crate::Domain`], which alone may be infinite.
    pub fn is_numeric(&self) -> bool {
        crate::Domain::of_value_type(self).is_some()
    }

    /// The range a percentage of a range is stored in, which its value may leave: [0, 1] (0% to
    /// 100%) for a `Percentage`, [-1, 1] for a `SignedPercentage`; `None` for any other
    /// ValueType. See `318-Percentages of a Range.md`.
    pub fn percentage_range(self) -> Option<ValueRange> {
        match self {
            ValueType::Percentage => Some(ValueRange::new(0.0, 1.0)),
            ValueType::SignedPercentage => Some(ValueRange::new(-1.0, 1.0)),
            _ => None,
        }
    }

    /// The range a value shown in percent is a fraction of, which it may leave: a percentage of a
    /// range's ([`Self::percentage_range`]), or an `Opacity`'s, [0, 1], which no reading remaps;
    /// `None` for any other ValueType.
    pub fn fraction_range(self) -> Option<ValueRange> {
        match self {
            ValueType::Opacity => Some(ValueRange::new(0.0, 1.0)),
            value_type => value_type.percentage_range(),
        }
    }

    /// Whether it is a single number of one component, whatever it measures: what a function of
    /// one number takes as its parameter, and the keys a curve shapes with handles.
    pub fn is_scalar_number(self) -> bool {
        matches!(
            self,
            ValueType::Number
                | ValueType::Percentage
                | ValueType::SignedPercentage
                | ValueType::Opacity
                | ValueType::Length
                | ValueType::SignedDistance
                | ValueType::Frequency
        )
    }

    /// Whether arithmetic is done on it, component by component, in floats
    /// (`GenericBound::Arithmetic`): a scalar number, an angle, a position, a displacement, a size,
    /// a vector - not an integer, nor what has a meaning of its own a sum would break (a direction,
    /// a rotation, a colour, a time).
    pub fn is_arithmetic(self) -> bool {
        match self {
            ValueType::Number
            | ValueType::Percentage
            | ValueType::SignedPercentage
            | ValueType::Opacity
            | ValueType::Length
            | ValueType::SignedDistance
            | ValueType::Frequency
            | ValueType::Angle
            | ValueType::Position2D
            | ValueType::Position3D
            | ValueType::Displacement2D
            | ValueType::Displacement3D
            | ValueType::Size2D
            | ValueType::Vector2
            | ValueType::Vector3
            | ValueType::Vector4 => true,
            ValueType::Integer
            | ValueType::Index
            | ValueType::Bool
            | ValueType::Color
            | ValueType::Radiance
            | ValueType::Direction2D
            | ValueType::Direction3D
            | ValueType::Rotation2D
            | ValueType::Rotation3D
            | ValueType::Text
            | ValueType::RichText
            | ValueType::Path
            | ValueType::Enum
            | ValueType::Event
            | ValueType::ImageSize
            | ValueType::ImageStorage
            | ValueType::TimePoint
            | ValueType::Duration
            | ValueType::Date
            | ValueType::Depth
            | ValueType::RelativeDepth
            | ValueType::IntVector2
            | ValueType::IntVector3
            | ValueType::IntVector4
            | ValueType::Matrix3
            | ValueType::Matrix4 => false,
        }
    }

    /// Whether two values of it mix into one between them (`Bound::Interpolable`): a number, an
    /// angle, a colour, a position, a direction, a rotation - not a text, a bool, an option nor an
    /// event, which have nothing between two of them.
    pub fn is_interpolable(self) -> bool {
        match self {
            ValueType::Number
            | ValueType::Percentage
            | ValueType::SignedPercentage
            | ValueType::Opacity
            | ValueType::Length
            | ValueType::SignedDistance
            | ValueType::Frequency
            | ValueType::Angle
            | ValueType::Color
            | ValueType::Radiance
            | ValueType::Position2D
            | ValueType::Position3D
            | ValueType::Displacement2D
            | ValueType::Displacement3D
            | ValueType::Direction2D
            | ValueType::Direction3D
            | ValueType::Rotation2D
            | ValueType::Rotation3D
            | ValueType::Size2D
            | ValueType::Vector2
            | ValueType::Vector3
            | ValueType::Vector4 => true,
            ValueType::Integer
            | ValueType::Index
            | ValueType::Bool
            | ValueType::Text
            | ValueType::RichText
            | ValueType::Path
            | ValueType::Enum
            | ValueType::Event
            | ValueType::ImageSize
            | ValueType::ImageStorage
            | ValueType::TimePoint
            | ValueType::Duration
            | ValueType::Date
            | ValueType::Depth
            | ValueType::RelativeDepth
            | ValueType::IntVector2
            | ValueType::IntVector3
            | ValueType::IntVector4
            | ValueType::Matrix3
            | ValueType::Matrix4 => false,
        }
    }

    /// `Color` or `Radiance`: what a colour encoding stores.
    pub const fn is_color(&self) -> bool {
        matches!(self, ValueType::Color | ValueType::Radiance)
    }

    /// `Position2D` or `Position3D`: a point of a scene, which a function lifted is read at.
    pub fn is_position(&self) -> bool {
        matches!(self, ValueType::Position2D | ValueType::Position3D)
    }

    /// Whether it is measured in its dimension's one unit (`frame.rs`): half the image's height
    /// in 2D, a meter in 3D.
    pub fn is_in_frame_units(self) -> bool {
        match self {
            ValueType::Length
            | ValueType::SignedDistance
            | ValueType::Position2D
            | ValueType::Displacement2D
            | ValueType::Size2D
            | ValueType::Position3D
            | ValueType::Displacement3D => true,
            ValueType::Number
            | ValueType::Integer
            | ValueType::Index
            | ValueType::Bool
            | ValueType::Percentage
            | ValueType::SignedPercentage
            | ValueType::Opacity
            | ValueType::Angle
            | ValueType::Duration
            | ValueType::TimePoint
            | ValueType::Frequency
            | ValueType::Color
            | ValueType::Radiance
            | ValueType::Vector2
            | ValueType::Direction2D
            | ValueType::IntVector2
            | ValueType::ImageSize
            | ValueType::Vector3
            | ValueType::Direction3D
            | ValueType::IntVector3
            | ValueType::Vector4
            | ValueType::IntVector4
            | ValueType::Text
            | ValueType::RichText
            | ValueType::Path
            | ValueType::Enum
            | ValueType::Event
            | ValueType::Rotation2D
            | ValueType::Rotation3D
            | ValueType::ImageStorage
            | ValueType::Date
            | ValueType::Depth
            | ValueType::RelativeDepth
            | ValueType::Matrix3
            | ValueType::Matrix4 => false,
        }
    }

    /// Whether its encoding has a choice (a colour's space, an angle's
    /// unit, a direction's frame): what every reader of it declares it
    /// accepts and every producer of it what it produces. A shader's type
    /// says only its format.
    pub fn has_encoding_choice(&self) -> bool {
        match self {
            ValueType::Color
            | ValueType::Radiance
            | ValueType::Angle
            | ValueType::Rotation2D
            | ValueType::TimePoint
            | ValueType::Duration
            | ValueType::Direction3D => true,
            // One unit per dimension (`slots`'s `frame.rs`), a 3D position in the scene's
            // frame.
            ValueType::Length
            | ValueType::SignedDistance
            | ValueType::Position2D
            | ValueType::Position3D
            | ValueType::Displacement2D
            | ValueType::Displacement3D
            | ValueType::Size2D => false,
            ValueType::Number
            | ValueType::Integer
            | ValueType::Index
            | ValueType::Percentage
            | ValueType::SignedPercentage
            | ValueType::Opacity
            | ValueType::Bool
            | ValueType::Text
            | ValueType::RichText
            | ValueType::Path
            | ValueType::Enum
            | ValueType::Event
            | ValueType::Direction2D
            | ValueType::Rotation3D
            | ValueType::Frequency
            | ValueType::ImageSize
            | ValueType::ImageStorage
            | ValueType::Date
            | ValueType::Depth
            | ValueType::RelativeDepth
            | ValueType::Vector2
            | ValueType::Vector3
            | ValueType::Vector4
            | ValueType::IntVector2
            | ValueType::IntVector3
            | ValueType::IntVector4
            | ValueType::Matrix3
            | ValueType::Matrix4 => false,
        }
    }

    /// `self` is `other`, or reaches it through the direct subtype relations
    /// (`supertypes`).
    pub fn is_subtype_of(&self, other: &ValueType) -> bool {
        self == other
            || supertypes(*self)
                .iter()
                .any(|(supertype, _)| supertype.is_subtype_of(other))
    }

    /// The ValueType a value of it is held as: an `Index` as an `Integer`, having
    /// no encoding or value of its own, every other ValueType as itself.
    pub fn held_as(self) -> ValueType {
        match self {
            ValueType::Index => ValueType::Integer,
            value_type => value_type,
        }
    }

    /// Whether its numbers are whole: fitted into a domain, dragged and
    /// stored as integers.
    pub fn is_integer(self) -> bool {
        matches!(
            self,
            ValueType::Integer
                | ValueType::Index
                | ValueType::IntVector2
                | ValueType::IntVector3
                | ValueType::IntVector4
                | ValueType::ImageSize
        )
    }

    /// How many numbers a value of it is; `None` for a ValueType not made of
    /// numbers.
    pub fn component_count(self) -> Option<u8> {
        match self {
            ValueType::Number
            | ValueType::Integer
            | ValueType::Index
            | ValueType::Percentage
            | ValueType::SignedPercentage
            | ValueType::Opacity
            | ValueType::Bool
            | ValueType::Angle
            | ValueType::Length
            | ValueType::SignedDistance
            | ValueType::Rotation2D
            | ValueType::Frequency
            | ValueType::TimePoint
            | ValueType::Duration
            | ValueType::Date
            | ValueType::Depth
            | ValueType::RelativeDepth => Some(1),
            ValueType::Position2D
            | ValueType::Displacement2D
            | ValueType::Direction2D
            | ValueType::Size2D
            | ValueType::ImageSize
            | ValueType::Vector2
            | ValueType::IntVector2 => Some(2),
            ValueType::Position3D
            | ValueType::Displacement3D
            | ValueType::Direction3D
            | ValueType::Vector3
            | ValueType::IntVector3 => Some(3),
            ValueType::Vector4
            | ValueType::IntVector4
            | ValueType::Rotation3D
            | ValueType::Color
            | ValueType::Radiance => Some(4),
            ValueType::Matrix3 => Some(9),
            ValueType::Matrix4 => Some(16),
            ValueType::Text
            | ValueType::RichText
            | ValueType::Path
            | ValueType::Enum
            | ValueType::Event
            | ValueType::ImageStorage => None,
        }
    }

    /// The ValueTypes it converts into directly, with a single sensible reading, and how it reads
    /// as each: the steps of a subtype conversion.
    pub fn supertypes(self) -> &'static [(ValueType, SubtypeReading)] {
        supertypes(self)
    }

    /// The first step of the path a value of it takes into `supertype`: its first supertype
    /// reaching it. `None` when it is `supertype`, or does not reach it.
    pub fn subtype_step_towards(self, supertype: ValueType) -> Option<(ValueType, SubtypeReading)> {
        if self == supertype {
            return None;
        }
        (supertypes(self).iter().copied()).find(|(next, _)| next.is_subtype_of(&supertype))
    }

    /// How a value of it reads as one of `supertype`, along its path there
    /// ([`Self::subtype_step_towards`]): the one step on it that keeps no value as it is - an
    /// `Integer` read as a `Color` a grey - else `Kept`. `None` when it is no subtype of
    /// `supertype`.
    pub fn subtype_reading(self, supertype: ValueType) -> Option<SubtypeReading> {
        if !self.is_subtype_of(&supertype) {
            return None;
        }
        let mut value_type = self;
        while let Some((next, reading)) = value_type.subtype_step_towards(supertype) {
            match reading {
                SubtypeReading::Kept => value_type = next,
                SubtypeReading::Grey | SubtypeReading::WhiteAtAlpha => return Some(reading),
            }
        }
        Some(SubtypeReading::Kept)
    }
}

/// How a value reads as one of a direct supertype of its ValueType ([`ValueType::supertypes`]).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum SubtypeReading {
    /// The same value, or the same thing said in the supertype: an `Integer` as a `Number`, a
    /// `Color` as the light it shows, `Radiance` (1 is the reference white).
    Kept,
    /// A level shown as the opaque grey of that Oklab lightness: 0 black, 1 white, 0.5 a grey that
    /// looks halfway ([`ColorToNumber::Lightness`] reads it back).
    ///
    /// [`ColorToNumber::Lightness`]: crate::ColorToNumber::Lightness
    Grey,
    /// An `Opacity` shown as white at that alpha, never a grey.
    /// See `324-Sprites Draw Any Image.md`.
    WhiteAtAlpha,
}

/// The ValueTypes `value_type` converts into with a single sensible reading, and how: a value
/// kept (`Integer` into `Number`), a greyscale read as grey (`Number` into `Color`), an `Opacity`
/// read as white at that alpha (into `Color`) or as its number, a `Color` read as `Radiance`, a
/// meaningful vector read as a generic one.
fn supertypes(value_type: ValueType) -> &'static [(ValueType, SubtypeReading)] {
    use SubtypeReading::{Grey, Kept, WhiteAtAlpha};
    match value_type {
        ValueType::Index => &[(ValueType::Integer, Kept)],
        // False 0, true 1: black or white once a colour (`292-Bool Wires.md`).
        ValueType::Integer | ValueType::Bool => &[(ValueType::Number, Kept)],
        // `Percentage` is no subtype of `Number` (two readings: as is,
        // remapped), so it lists `Color` itself rather than reaching it
        // through `Number`.
        ValueType::Percentage | ValueType::Number => &[(ValueType::Color, Grey)],
        // A colour first: a path takes the first supertype reaching its end, so into a colour it
        // is white at that alpha, never the grey of a `Number`'s.
        ValueType::Opacity => &[(ValueType::Color, WhiteAtAlpha), (ValueType::Number, Kept)],
        ValueType::Color => &[(ValueType::Radiance, Kept)],
        ValueType::Text => &[(ValueType::RichText, Kept)],
        ValueType::ImageSize => &[(ValueType::Size2D, Kept), (ValueType::IntVector2, Kept)],
        ValueType::Position2D
        | ValueType::Displacement2D
        | ValueType::Direction2D
        | ValueType::Size2D
        | ValueType::IntVector2 => &[(ValueType::Vector2, Kept)],
        ValueType::Position3D
        | ValueType::Displacement3D
        | ValueType::Direction3D
        | ValueType::IntVector3 => &[(ValueType::Vector3, Kept)],
        ValueType::IntVector4 => &[(ValueType::Vector4, Kept)],
        ValueType::SignedPercentage
        | ValueType::RichText
        | ValueType::Path
        | ValueType::Enum
        | ValueType::Event
        | ValueType::Radiance
        | ValueType::Angle
        | ValueType::Length
        | ValueType::SignedDistance
        | ValueType::Rotation2D
        | ValueType::Rotation3D
        | ValueType::Frequency
        | ValueType::TimePoint
        | ValueType::Duration
        | ValueType::Date
        | ValueType::Depth
        | ValueType::RelativeDepth
        | ValueType::ImageStorage
        | ValueType::Vector2
        | ValueType::Vector3
        | ValueType::Vector4
        | ValueType::Matrix3
        | ValueType::Matrix4 => &[],
    }
}
