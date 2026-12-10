use super::ValueType;
use crate::SlotId;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::fmt;
use utils::{Result, first_duplicate, user_error};

/// What a leaf's values are a function of, never how they are stored. See
/// `306-Function Types.md`.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Form {
    /// One value.
    Value,
    /// A value for each value of its parameters, in order: an ImageFunction is a
    /// function of a `Position2D`.
    Function { parameters: Parameters },
    /// A value for each `Index` of a dynamic count.
    List,
}

/// The parameters of a [`Form::Function`]: at least one, each id a valid
/// [`SlotId`] and none repeated, which [`Parameters::new`] checks.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Parameters(pub(super) Cow<'static, [Parameter]>);

/// A parameter of a [`Form::Function`]: named, of a type.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct Parameter {
    /// A string, not a [`SlotId`], so the parameters of a function of a position can be
    /// constants; checked by [`Parameters::new`].
    pub id: Cow<'static, str>,
    #[serde(rename = "type")]
    pub value_type: ValueType,
}

/// The one parameter of a function of a `Position2D`.
const POSITION_2D: &[Parameter] = &[Parameter {
    id: Cow::Borrowed("position"),
    value_type: ValueType::Position2D,
}];

/// The one parameter of a function of a `Position3D`.
const POSITION_3D: &[Parameter] = &[Parameter {
    id: Cow::Borrowed("position"),
    value_type: ValueType::Position3D,
}];

/// The one parameter of a function of a number: a curve's, a colour ramp's.
const NUMBER_X: &[Parameter] = &[Parameter {
    id: Cow::Borrowed("x"),
    value_type: ValueType::Number,
}];

impl Form {
    /// A function of one `Number`, `x`.
    pub const FUNCTION_OF_A_NUMBER: Form = Form::Function {
        parameters: Parameters(Cow::Borrowed(NUMBER_X)),
    };

    /// A function of one `Position2D`, of any ValueType: of a colour, the form of an ImageFunction
    /// and of an ImageData.
    pub const FUNCTION_OF_A_POSITION_2D: Form = Form::Function {
        parameters: Parameters(Cow::Borrowed(POSITION_2D)),
    };

    /// A function of one `Position3D`.
    pub const FUNCTION_OF_A_POSITION_3D: Form = Form::Function {
        parameters: Parameters(Cow::Borrowed(POSITION_3D)),
    };

    /// Its parameters, for a function.
    pub fn parameters(&self) -> Option<&Parameters> {
        match self {
            Form::Function { parameters } => Some(parameters),
            Form::Value | Form::List => None,
        }
    }

    /// A function of one `Position2D`, whatever it gives.
    pub fn is_function_of_a_position_2d(&self) -> bool {
        self.is_function_of(ValueType::Position2D)
    }

    /// A function of one `Position3D`, whatever it gives.
    pub fn is_function_of_a_position_3d(&self) -> bool {
        self.is_function_of(ValueType::Position3D)
    }

    /// A function of one position, 2D or 3D: of the point its reader is evaluated at, once lifted.
    pub fn is_function_of_a_point(&self) -> bool {
        match self {
            Form::Function { parameters } => {
                matches!(parameters.as_slice(), [only] if only.value_type.is_position())
            }
            Form::Value | Form::List => false,
        }
    }

    /// Whether a function of it, wired into an input taking a function of `declared`, is read at
    /// the point its reader is evaluated at rather than called as it is: it takes a position,
    /// `declared` takes none - a point its code chooses, a raymarcher's, is no reader's point -
    /// and it does not fit `declared` as it is. An image into a `Number -> Color`. See
    /// `347-Lifting into Function Inputs.md`.
    pub fn lifts_into_function(&self, declared: &Form) -> bool {
        let takes_a_position = |form: &Form| {
            (form.parameters()).is_some_and(|parameters| {
                parameters
                    .value_types()
                    .any(|value_type| value_type.is_position())
            })
        };
        matches!(declared, Form::Function { .. })
            && takes_a_position(self)
            && !takes_a_position(declared)
            && !self.fits_into(declared)
    }

    /// A function of exactly one parameter, of `parameter`.
    pub fn is_function_of(&self, parameter: ValueType) -> bool {
        match self {
            Form::Function { parameters } => {
                matches!(parameters.as_slice(), [only] if only.value_type == parameter)
            }
            Form::Value | Form::List => false,
        }
    }

    /// The same form; or a single value into a function, a constant function
    /// (a colour into an ImageFunction input). A function fits a function of as many
    /// parameters when each of the other's is a subtype of its own -
    /// contravariant, since the other's caller passes them - or a percentage
    /// its own Number reads as is (a Keyframes of a Number called at an age,
    /// [`reads_as_is`]). A list fits only a list.
    pub fn fits_into(&self, other: &Form) -> bool {
        match (self, other) {
            (Form::Value, Form::Value | Form::Function { .. }) | (Form::List, Form::List) => true,
            (Form::Function { parameters }, Form::Function { parameters: others }) => {
                parameters.each_reads(others, |own, passed| passed.is_subtype_of(&own))
            }
            (Form::Value | Form::Function { .. }, Form::List)
            | (Form::Function { .. } | Form::List, Form::Value)
            | (Form::List, Form::Function { .. }) => false,
        }
    }

    /// The same form, a function's parameters compared by their ValueTypes in order: their ids
    /// only name them, a function of `p` is a function of `position`.
    pub fn is_same_as(&self, other: &Form) -> bool {
        match (self, other) {
            (Form::Function { parameters }, Form::Function { parameters: others }) => {
                parameters.value_types().eq(others.value_types())
            }
            (own, other) => own == other,
        }
    }

    /// Whether a function of it is called as a function of `other` with no code between them:
    /// each argument a caller of `other` passes its own parameter as it is - of its type, or a
    /// percentage its Number reads as is ([`reads_as_is`]). Any other form, only as the same form.
    pub fn calls_unconverted_as(&self, other: &Form) -> bool {
        match (self, other) {
            (Form::Function { parameters }, Form::Function { parameters: others }) => {
                parameters.each_reads(others, |own, passed| own == passed)
            }
            (own, other) => own == other,
        }
    }
}

/// Whether a parameter of `own` reads an argument of `passed` as it is: a percentage its Number
/// reads as is, 50% its 0.5, though a `Percentage` is no subtype of a `Number`. Never the
/// reverse, which would make a function of a Number and one of a percentage each a subtype of the
/// other: only matching reads a Number as a percentage ([`relabels_as_is`]).
// TODO(Slots) a parameter mismatch as a conversion with a chosen reading, like a wire's, once
// something converts a function's parameters on a wire, instead of this one exception.
pub(crate) fn reads_as_is(own: ValueType, passed: ValueType) -> bool {
    own == ValueType::Number && passed.percentage_range().is_some()
}

/// [`reads_as_is`] either way: a percentage read as its Number, 50% as 0.5, or a Number as its
/// percentage, 0.5 as 50% - the same number, relabelled. What matching ranks a conversion
/// (`TypeRank::Conversion`): Mix Colors' `t` takes a reader's Number.
pub(crate) fn relabels_as_is(own: ValueType, passed: ValueType) -> bool {
    reads_as_is(own, passed) || reads_as_is(passed, own)
}

impl Parameters {
    /// Whether they are as many as `passed`, each reading the argument a caller of `passed`
    /// passes it: as `accepts` accepts it, or as it is ([`reads_as_is`]).
    fn each_reads(
        &self,
        passed: &Parameters,
        accepts: impl Fn(ValueType, ValueType) -> bool,
    ) -> bool {
        let (own, passed) = (self.as_slice(), passed.as_slice());
        own.len() == passed.len()
            && own.iter().zip(passed).all(|(own, passed)| {
                accepts(own.value_type, passed.value_type)
                    || reads_as_is(own.value_type, passed.value_type)
            })
    }

    /// Errors on none, an id breaking the [`SlotId`] convention, or two
    /// sharing one id.
    pub fn new(parameters: Vec<Parameter>) -> Result<Self> {
        if parameters.is_empty() {
            return Err(user_error!("a function needs at least one parameter")
                .fix("leave `parameters` out for a single value"));
        }
        for parameter in &parameters {
            SlotId::new(parameter.id.as_ref())?;
        }
        if let Some(duplicate) = first_duplicate(parameters.iter().map(|parameter| &parameter.id)) {
            return Err(user_error!(
                "two parameters of a function have the id `{duplicate}`"
            ));
        }
        Ok(Self(parameters.into()))
    }

    pub fn as_slice(&self) -> &[Parameter] {
        &self.0
    }

    /// Each parameter's ValueType, in order.
    pub fn value_types(&self) -> impl Iterator<Item = ValueType> + '_ {
        self.0.iter().map(|parameter| parameter.value_type)
    }
}

/// Their ValueTypes: `Position 2D`, or `(Number, Number)` for several.
impl fmt::Display for Parameters {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let labels: Vec<&str> = (self.value_types())
            .map(|value_type| value_type.label())
            .collect();
        match labels[..] {
            [one] => formatter.write_str(one),
            _ => write!(formatter, "({})", labels.join(", ")),
        }
    }
}
