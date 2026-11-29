use super::ValueType;
use crate::SlotId;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use utils::{Result, first_duplicate, user_error};

/// What a leaf's values are a function of, never how they are stored: the
/// runtime derives its `Storage` from it. See `306-Function Types.md`.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Form {
    /// One value.
    Value,
    /// A value for each value of its parameters, in order: an image is a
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
    /// A string, not a [`SlotId`], so the image and volume parameters can be
    /// constants; checked by [`Parameters::new`].
    pub id: Cow<'static, str>,
    #[serde(rename = "type")]
    pub value_type: ValueType,
}

/// An image's one parameter.
const POSITION_2D: &[Parameter] = &[Parameter {
    id: Cow::Borrowed("position"),
    value_type: ValueType::Position2D,
}];

/// A volume's one parameter.
const POSITION_3D: &[Parameter] = &[Parameter {
    id: Cow::Borrowed("position"),
    value_type: ValueType::Position3D,
}];

impl Form {
    /// A function of one `Position2D`.
    pub const IMAGE: Form = Form::Function {
        parameters: Parameters(Cow::Borrowed(POSITION_2D)),
    };

    /// A function of one `Position3D`.
    pub const VOLUME: Form = Form::Function {
        parameters: Parameters(Cow::Borrowed(POSITION_3D)),
    };

    /// A function of one `Position2D`, whatever it gives.
    pub fn is_image(&self) -> bool {
        self.is_function_of(ValueType::Position2D)
    }

    /// A function of one `Position3D`, whatever it gives.
    pub fn is_volume(&self) -> bool {
        self.is_function_of(ValueType::Position3D)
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
    /// (a colour into an image input). A function fits a function of as many
    /// parameters when each of the other's is a subkind of its own -
    /// contravariant, since the other's caller passes them. A list fits only
    /// a list.
    pub fn fits_into(&self, other: &Form) -> bool {
        match (self, other) {
            (Form::Value, Form::Value | Form::Function { .. }) | (Form::List, Form::List) => true,
            (Form::Function { parameters }, Form::Function { parameters: others }) => {
                let (own, passed) = (parameters.as_slice(), others.as_slice());
                own.len() == passed.len()
                    && own
                        .iter()
                        .zip(passed)
                        .all(|(own, passed)| passed.value_type.is_subkind_of(&own.value_type))
            }
            (Form::Value | Form::Function { .. }, Form::List)
            | (Form::Function { .. } | Form::List, Form::Value)
            | (Form::List, Form::Function { .. }) => false,
        }
    }
}

impl Parameters {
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
}
