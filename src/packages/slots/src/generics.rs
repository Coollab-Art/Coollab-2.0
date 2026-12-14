//! A generic parameter a scene declares (`T`), within a bound (`Interpolable`): the slots naming
//! it take any ValueType the bound admits, all the same one at a placement, which binds it from
//! what is wired into them (`Interface::bind`), a wire of another ValueType converted into the
//! binding ([`GenericBound::admits_converted`]): a Time Point into a Number. A Bundle input taking any Table holding its
//! members is generic too, structurally ([`Genericity::Subtype`]). See `260-Generic Interfaces.md`.

use crate::{Encoding, LeafType, SlotId, ValueType, ValueTypeStep};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::str::FromStr;
use strum::IntoEnumIterator;
use utils::{Error, Result, user_error};

/// The name of a generic parameter: `T`. An identifier starting with an uppercase letter, so it
/// reads as a type in WGSL, which names it.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct GenericName(String);

impl GenericName {
    /// A user error for a name that is no identifier starting with an uppercase letter.
    pub fn new(name: impl Into<String>) -> Result<Self> {
        let name = name.into();
        let mut characters = name.chars();
        let starts_uppercase = characters
            .next()
            .is_some_and(|first| first.is_ascii_uppercase());
        if !starts_uppercase || !characters.all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(user_error!("`{name}` names no generic parameter").fix(
                "name it with letters, digits and `_`, starting with an uppercase letter: `T`",
            ));
        }
        Ok(Self(name))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for GenericName {
    type Error = Error;
    fn try_from(name: String) -> Result<Self> {
        Self::new(name)
    }
}

impl From<GenericName> for String {
    fn from(name: GenericName) -> String {
        name.0
    }
}

impl fmt::Display for GenericName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// What a generic parameter may be bound to.
#[derive(
    Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize, strum::EnumIter, strum::Display,
)]
pub enum GenericBound {
    /// A ValueType two values of which mix into one between them
    /// (`ValueType::is_interpolable`), but a colour: what a Mix takes. A colour mixes in a space
    /// chosen for it, which Mix Colors takes.
    Interpolable,
    /// A `Color` or a `Radiance`, one value or an image: a blur of a `Color` gives one, of
    /// `Radiance` `Radiance`. A number reaches it through the wire's grey, binding it to `Color`.
    ColorOrRadiance,
    /// A number or a vector of floats, what arithmetic is done on component by component
    /// ([`ValueType::is_arithmetic`]).
    Arithmetic,
}

/// Attached to the refusal of a colour where an Interpolable is taken, for an app to name what
/// mixes colours in a space the user picks.
#[derive(Debug)]
pub struct ColorsMixInAPickedSpace;

impl GenericBound {
    /// What the user reads it as, on a pin nothing binds yet.
    pub fn label(self) -> &'static str {
        match self {
            GenericBound::Interpolable => "Interpolable",
            GenericBound::ColorOrRadiance => "Color or Radiance",
            GenericBound::Arithmetic => "Number or Vector",
        }
    }

    pub fn admits(self, value_type: ValueType) -> bool {
        (match self {
            GenericBound::Interpolable => value_type.is_interpolable(),
            GenericBound::ColorOrRadiance => value_type.is_color(),
            GenericBound::Arithmetic => value_type.is_arithmetic(),
        }) && !self.refuses(value_type)
    }

    /// `refusal`, of `value_type`, which it admits not, in a slot naming it, with what a user can
    /// do instead where something can.
    pub fn explain_refusal(self, value_type: ValueType, refusal: Error) -> Error {
        if self.refuses(value_type) {
            return refusal
                .fix("mix colours with what mixes them in a colour space you pick")
                .attach(ColorsMixInAPickedSpace);
        }
        refusal
    }

    /// The ValueType its slots are known as until a placement binds them, and what a placement
    /// wiring nothing into them binds it to.
    pub fn unbound_value_type(self) -> ValueType {
        match self {
            GenericBound::Interpolable | GenericBound::Arithmetic => ValueType::Number,
            GenericBound::ColorOrRadiance => ValueType::Color,
        }
    }

    /// What a wire of `wired`, which it does not admit, binds it to where no wire it admits does:
    /// the nearest supertype of `wired` it admits (an `Integer` binds a `Number`, a grey a
    /// `Color`), else its unbound ValueType.
    pub fn binding_for_unadmitted(self, wired: ValueType) -> ValueType {
        let mut nearest_first = VecDeque::from([wired]);
        while let Some(value_type) = nearest_first.pop_front() {
            if self.admits(value_type) {
                return value_type;
            }
            nearest_first.extend(
                value_type
                    .supertypes()
                    .iter()
                    .map(|(supertype, _)| *supertype),
            );
        }
        self.unbound_value_type()
    }

    /// Whether a wire of `wired`, which it does not admit, converts into a slot naming it once
    /// bound to `binding`. Never for a colour into an Interpolable. Asks the ValueTypes only: the
    /// wire's own plug into the bound slot (`crate::plug`) still decides, and allows no wire this
    /// refuses.
    pub fn admits_converted(self, wired: &LeafType, binding: ValueType) -> bool {
        let value_type = *wired.value_type();
        if self.refuses(value_type) {
            return false;
        }
        // Only a function of a position is drawn: anything else of distances reads as them.
        if value_type == ValueType::SignedDistance && !wired.is_function_of_a_position_2d() {
            return ValueTypeStep::route_between(&value_type, &binding).is_some();
        }
        ValueTypeStep::between(&value_type, &binding).is_some()
    }

    /// Whether it refuses `value_type` outright, even converted: a colour where an Interpolable is
    /// taken, which mixes in a space picked for it.
    fn refuses(self, value_type: ValueType) -> bool {
        self == GenericBound::Interpolable && value_type.is_color()
    }

    /// `declared`, a leaf naming it, once bound to `value_type`: of its form and wrappers.
    pub fn bound_leaf(self, declared: &LeafType, value_type: ValueType) -> Result<LeafType> {
        LeafType::new(value_type, declared.form().clone(), declared.wrappers())
    }
}

impl FromStr for GenericBound {
    type Err = Error;
    fn from_str(name: &str) -> Result<Self> {
        GenericBound::iter()
            .find(|bound| bound.to_string() == name)
            .ok_or_else(|| {
                let known = GenericBound::iter()
                    .map(|bound| format!("`{bound}`"))
                    .collect::<Vec<_>>()
                    .join(", ");
                user_error!("`{name}` is no bound").fix(format!("bound it by one of {known}"))
            })
    }
}

/// The ValueType each generic parameter is bound to, by name: a placement's, or a reading's.
pub type ParameterBindings = BTreeMap<GenericName, ValueType>;

/// The encoding each generic parameter named by slots of code is bound to, by name, which every
/// slot naming it shares, its ValueType the parameter's (`Encoding::value_type`).
pub type ParameterEncodings = BTreeMap<GenericName, Encoding>;

/// A generic parameter: its name, and what it may be bound to.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct Generic {
    pub name: GenericName,
    pub bound: GenericBound,
}

impl Generic {
    pub fn new(name: GenericName, bound: GenericBound) -> Self {
        Self { name, bound }
    }

    /// What it is bound to: `placed`, else its bound's unbound ValueType
    /// ([`GenericBound::unbound_value_type`]). A user error for a binding its bound admits not.
    pub fn binding(&self, placed: Option<ValueType>) -> Result<ValueType> {
        let binding = placed.unwrap_or_else(|| self.bound.unbound_value_type());
        if !self.bound.admits(binding) {
            let error = user_error!(
                "`{}` is bound to a {}, which is not {}",
                self.name,
                binding.label(),
                self.bound.label()
            );
            return Err(self.bound.explain_refusal(binding, error));
        }
        Ok(binding)
    }

    /// The parameter of the input `input` alone, of any colour: `T_image`, so that each such
    /// input of a scene binds to what is wired into it, independently of the others.
    pub fn any_colour_of(input: &SlotId) -> Result<Self> {
        Ok(Self::new(
            GenericName::new(format!("T_{input}"))?,
            GenericBound::ColorOrRadiance,
        ))
    }
}

/// How an input is generic.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Genericity {
    /// A Bundle bound to the type of what is wired into it, a subtype of its declared one - which
    /// a Table of no column makes "any Table" - rather than read as its declared type: a Sort
    /// takes every Table whole, its extra columns included, and an output the same as it
    /// (`OutputContent::SameAs`) gives them back.
    Subtype,
    /// Its ValueType is the parameter's binding: a leaf `T`, or a Table naming it
    /// (`KeyframeTable<T>`, `NamedTable`). Declared as the parameter's unbound ValueType
    /// ([`GenericBound::unbound_value_type`]).
    Parameter(Generic),
    /// A leaf taking a scene called on each row of the Table the input of this id is bound to: a
    /// function of that Table's columns ([`crate::row_function_type`]), declared as the single
    /// value it gives.
    CalledOnRowsOf(SlotId),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_generic_name_starts_with_an_uppercase_letter() {
        assert!(GenericName::new("T").is_ok());
        assert!(GenericName::new("Item_2").is_ok());
        assert!(GenericName::new("t").is_err());
        assert!(GenericName::new("T-1").is_err());
        assert!(GenericName::new("").is_err());
    }

    #[test]
    fn a_bound_is_read_by_its_name() {
        assert_eq!(
            "Interpolable".parse::<GenericBound>().unwrap(),
            GenericBound::Interpolable
        );
        assert!("Mixable".parse::<GenericBound>().is_err());
    }

    #[test]
    fn any_colour_binds_a_grey_to_color_and_converts_no_text() {
        let bound = GenericBound::ColorOrRadiance;
        assert_eq!(
            bound.binding_for_unadmitted(ValueType::Number),
            ValueType::Color
        );
        assert_eq!(
            bound.binding_for_unadmitted(ValueType::Opacity),
            ValueType::Color
        );
        let text = LeafType::single(ValueType::Text);
        assert!(!bound.admits_converted(&text, bound.binding_for_unadmitted(ValueType::Text)));
    }

    /// Arithmetic binds the numbers and vectors of floats one code serves: not an integer, whose
    /// code has no `cos` nor float literal, nor a value a sum would break. Those it converts, into
    /// their nearest supertype it binds, else into a `Number`.
    #[test]
    fn arithmetic_binds_numbers_and_vectors_of_floats_and_converts_the_rest() {
        let bound = GenericBound::Arithmetic;
        for admitted in [ValueType::Length, ValueType::Position2D, ValueType::Vector3] {
            assert!(bound.admits(admitted), "{admitted:?}");
        }
        for (converted, binding) in [
            (ValueType::Integer, ValueType::Number),
            (ValueType::Bool, ValueType::Number),
            (ValueType::Direction2D, ValueType::Vector2),
            (ValueType::ImageSize, ValueType::Size2D),
            (ValueType::TimePoint, ValueType::Number),
            (ValueType::Color, ValueType::Number),
        ] {
            assert!(!bound.admits(converted), "{converted:?}");
            assert_eq!(
                bound.binding_for_unadmitted(converted),
                binding,
                "{converted:?}"
            );
            assert!(
                bound.admits_converted(&LeafType::single(converted), binding),
                "{converted:?}"
            );
        }
        let text = LeafType::single(ValueType::Text);
        assert!(!bound.admits_converted(&text, ValueType::Number));
    }

    /// A colour mixes in a space picked for it: never read as a number where a Mix takes one.
    #[test]
    fn interpolable_converts_no_colour() {
        let bound = GenericBound::Interpolable;
        for colour in [ValueType::Color, ValueType::Radiance] {
            assert!(!bound.admits_converted(&LeafType::single(colour), ValueType::Number));
        }
        assert!(bound.admits_converted(&LeafType::single(ValueType::TimePoint), ValueType::Number));
    }
}
