use super::ValueType;
use serde::Deserialize;
use std::borrow::Cow;
use std::fmt;
use utils::{Result, user_error};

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

/// The parameters of a [`Form::Function`], at least one ([`Parameters::new`]): their ValueTypes
/// in order. A parameter has no name: the code calling a function passes its arguments by
/// position, and the code of a function names its own
/// (`360-Function Parameters Without Names.md`).
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Parameters(pub(super) Cow<'static, [ValueType]>);

impl Form {
    /// A function of one `Number`.
    pub const FUNCTION_OF_A_NUMBER: Form = Form::Function {
        parameters: Parameters(Cow::Borrowed(&[ValueType::Number])),
    };

    /// A function of one `Percentage`: of a curve, a `Position2D` along it from its start to its
    /// end.
    pub const FUNCTION_OF_A_PERCENTAGE: Form = Form::Function {
        parameters: Parameters(Cow::Borrowed(&[ValueType::Percentage])),
    };

    /// A function of one `Position2D`, of any ValueType: of a colour, the form of an ImageFunction
    /// and of an ImageData.
    pub const FUNCTION_OF_A_POSITION_2D: Form = Form::Function {
        parameters: Parameters(Cow::Borrowed(&[ValueType::Position2D])),
    };

    /// A function of one `Position3D`.
    pub const FUNCTION_OF_A_POSITION_3D: Form = Form::Function {
        parameters: Parameters(Cow::Borrowed(&[ValueType::Position3D])),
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
                matches!(parameters.value_types(), [only] if only.is_position())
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
                    .iter()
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
                matches!(parameters.value_types(), [only] if *only == parameter)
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
        let (own, passed) = (self.value_types(), passed.value_types());
        own.len() == passed.len()
            && (own.iter().zip(passed))
                .all(|(&own, &passed)| accepts(own, passed) || reads_as_is(own, passed))
    }

    /// Errors on none.
    pub fn new(parameters: Vec<ValueType>) -> Result<Self> {
        if parameters.is_empty() {
            return Err(user_error!("a function needs at least one parameter")
                .fix("leave `parameters` out for a single value"));
        }
        Ok(Self(parameters.into()))
    }

    /// Each parameter's ValueType, in order.
    pub fn value_types(&self) -> &[ValueType] {
        &self.0
    }
}

/// Their ValueTypes: `Position 2D`, or `(Number, Number)` for several.
impl fmt::Display for Parameters {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let labels: Vec<&str> = (self.0.iter())
            .map(|value_type| value_type.label())
            .collect();
        match labels[..] {
            [one] => formatter.write_str(one),
            _ => write!(formatter, "({})", labels.join(", ")),
        }
    }
}

/// A function's parameters as a file writes them: each its type's name, `"Position2D"`. What
/// 2.0.0-alpha.2 wrote, an object naming the parameter, `{id: "p", type: "Position2D"}`, is still
/// read, its id dropped. `T` is the type a name reads as: a `ValueType`, or a declaration's
/// `DeclaredValueType`.
pub(crate) fn written_parameter_types<'de, D, T>(
    deserializer: D,
) -> std::result::Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    use serde::de::Error as _;
    (Vec::<serde_json::Value>::deserialize(deserializer)?.into_iter())
        .map(|written| {
            let name = match written {
                serde_json::Value::Object(mut named) => named.remove("type").ok_or_else(|| {
                    D::Error::custom("a parameter written as an object names its `type`")
                })?,
                name => name,
            };
            serde_json::from_value(name).map_err(D::Error::custom)
        })
        .collect()
}
