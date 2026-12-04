//! A type as a file declares it, by hand: a ValueType's name for one value (`"Length"`), the
//! object of a [`LeafType`] for a wrapped one (`{value_type: "Color", with_alpha: true}`), or a
//! function, `{parameters: [{id: "p", type: "Position2D"}], returns: "SignedDistance"}`, what it
//! returns declared with the encoding its code computes it in when it has a choice
//! (`returns: {type: "Color", space: "LinearSrgb", alpha: "Premultiplied"}`).

use crate::{
    AlphaEncoding, AngleUnit, DeclaredEncoding, DeclaredSpace, Form, LeafType, Parameter,
    Parameters, ValueType, Wrappers,
};
use serde::{Deserialize, Serialize};
use utils::{Result, ResultExt, user_error};

/// A type a file declares ([`Self::leaf_type`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "serde_json::Value", into = "DeclaredTypeParts")]
pub enum DeclaredType {
    /// One value, maybe wrapped, or a list.
    Value(LeafType),
    Function(DeclaredFunction),
}

/// A function as a file declares it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeclaredFunction {
    pub parameters: Vec<Parameter>,
    pub returns: DeclaredValue,
}

/// A value as a file declares it where it is no slot: what a function returns. Its encoding sits
/// beside its type, as a slot's does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "serde_json::Value", into = "DeclaredValueParts")]
pub struct DeclaredValue {
    pub declared_leaf: LeafType,
    pub encoding: DeclaredEncoding,
}

impl DeclaredType {
    /// The type it declares, a colour declaring an alpha having one. `encoding`, what the slot
    /// declaring it declares beside it, is read for a single value only: a function's returned
    /// value declares its own, inside.
    pub fn leaf_type(&self, encoding: &DeclaredEncoding) -> Result<LeafType> {
        match self {
            DeclaredType::Value(leaf) => Ok(encoding.with_implied_alpha(leaf.clone())),
            DeclaredType::Function(function) => {
                let returned = &function.returns;
                let parameters =
                    Parameters::new(function.parameters.clone()).context("in its `parameters`")?;
                Ok(returned.leaf_type().in_form(Form::Function { parameters }))
            }
        }
    }

    /// The encoding its code reads or computes a value of it in: `beside`, what the slot declares
    /// beside its type, for a single value; what a function declares it returns. A user error on
    /// a function's slot declaring one beside its type.
    pub fn encoding(&self, beside: DeclaredEncoding) -> Result<DeclaredEncoding> {
        match self {
            DeclaredType::Value(_) => Ok(beside),
            DeclaredType::Function(function) => {
                if beside != DeclaredEncoding::default() {
                    return Err(user_error!(
                        "it declares a `space`, an `alpha` or a `unit` beside a function's type"
                    )
                    .fix(r#"declare them with what the function returns: `returns: {type: "Color", space: "LinearSrgb", alpha: "Premultiplied"}`"#));
                }
                Ok(function.returns.encoding)
            }
        }
    }
}

impl DeclaredValue {
    /// Its type, a colour declaring an alpha having one.
    pub fn leaf_type(&self) -> LeafType {
        self.encoding.with_implied_alpha(self.declared_leaf.clone())
    }
}

impl From<LeafType> for DeclaredType {
    fn from(leaf: LeafType) -> Self {
        DeclaredType::Value(leaf)
    }
}

impl DeclaredEncoding {
    /// `leaf`, with alpha if it is a colour declaring one: `alpha: "Straight"` says its code reads
    /// one.
    pub fn with_implied_alpha(&self, leaf: LeafType) -> LeafType {
        let declares_alpha = matches!(
            self.alpha,
            Some(AlphaEncoding::Straight | AlphaEncoding::Premultiplied)
        );
        if declares_alpha && *leaf.value_type() == ValueType::Color {
            leaf.with_alpha()
        } else {
            leaf
        }
    }
}

/// A ValueType's name, `{parameters, returns}` or a [`LeafType`]'s object: told apart by hand
/// rather than `untagged`, so a malformed one says what is wrong with it.
impl TryFrom<serde_json::Value> for DeclaredType {
    type Error = utils::Error;
    fn try_from(declared: serde_json::Value) -> Result<Self> {
        if declared.get("returns").is_some() {
            return Ok(DeclaredType::Function(serde_json::from_value(declared)?));
        }
        let leaf = leaf_of(declared)?;
        if let Form::Function { .. } = leaf.form() {
            return Err(user_error!("a function's type declares its `value_type`").fix(
                r#"declare what it returns instead: `{parameters: [{id: "p", type: "Position2D"}], returns: "SignedDistance"}`"#,
            ));
        }
        Ok(DeclaredType::Value(leaf))
    }
}

impl TryFrom<serde_json::Value> for DeclaredValue {
    type Error = utils::Error;
    fn try_from(declared: serde_json::Value) -> Result<Self> {
        if !declared.is_object() {
            return Ok(Self {
                declared_leaf: leaf_of(declared)?,
                encoding: DeclaredEncoding::default(),
            });
        }
        let parts: DeclaredValueObject = serde_json::from_value(declared)?;
        let declared_leaf = leaf_of(parts.value_type)?;
        if *declared_leaf.form() != Form::Value {
            return Err(
                user_error!("a function returns a function or a list").fix("return one value")
            );
        }
        Ok(Self {
            declared_leaf,
            encoding: DeclaredEncoding {
                space: parts.space,
                alpha: parts.alpha,
                unit: parts.unit,
            },
        })
    }
}

/// A ValueType's name, or a [`LeafType`]'s object.
fn leaf_of(declared: serde_json::Value) -> Result<LeafType> {
    if declared.is_string() {
        let value_type: ValueType = serde_json::from_value(declared)?;
        return Ok(LeafType::single(value_type));
    }
    Ok(serde_json::from_value(declared)?)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeclaredValueObject {
    #[serde(rename = "type")]
    value_type: serde_json::Value,
    #[serde(default)]
    space: Option<DeclaredSpace>,
    #[serde(default)]
    alpha: Option<AlphaEncoding>,
    #[serde(default)]
    unit: Option<AngleUnit>,
}

/// How a [`DeclaredType`] is written back: a name where it is one value with no wrapper.
#[derive(Serialize)]
#[serde(untagged)]
enum DeclaredTypeParts {
    Named(ValueType),
    Value(LeafType),
    Function(DeclaredFunction),
}

impl From<DeclaredType> for DeclaredTypeParts {
    fn from(declared: DeclaredType) -> Self {
        match declared {
            DeclaredType::Value(leaf)
                if *leaf.form() == Form::Value && leaf.wrappers() == Wrappers::NONE =>
            {
                DeclaredTypeParts::Named(*leaf.value_type())
            }
            DeclaredType::Value(leaf) => DeclaredTypeParts::Value(leaf),
            DeclaredType::Function(function) => DeclaredTypeParts::Function(function),
        }
    }
}

#[derive(Serialize)]
struct DeclaredValueParts {
    #[serde(rename = "type")]
    value_type: LeafType,
    #[serde(skip_serializing_if = "Option::is_none")]
    space: Option<DeclaredSpace>,
    #[serde(skip_serializing_if = "Option::is_none")]
    alpha: Option<AlphaEncoding>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unit: Option<AngleUnit>,
}

impl From<DeclaredValue> for DeclaredValueParts {
    fn from(declared: DeclaredValue) -> Self {
        Self {
            value_type: declared.declared_leaf,
            space: declared.encoding.space,
            alpha: declared.encoding.alpha,
            unit: declared.encoding.unit,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ColorSpace;

    fn read(json: &str) -> Result<LeafType> {
        let declared: DeclaredType = serde_json::from_str(json)?;
        declared.leaf_type(&DeclaredEncoding::default())
    }

    #[test]
    fn a_name_is_one_value_of_it() {
        assert_eq!(
            read(r#""Length""#).unwrap(),
            LeafType::single(ValueType::Length)
        );
    }

    #[test]
    fn a_function_returns_its_value_type() {
        let shape = read(
            r#"{"parameters": [{"id": "p", "type": "Position2D"}], "returns": "SignedDistance"}"#,
        )
        .unwrap();
        assert!(shape.form().is_function_of(ValueType::Position2D));
        assert_eq!(*shape.value_type(), ValueType::SignedDistance);
    }

    /// What it returns declares its encoding beside its type, an alpha giving a colour one.
    #[test]
    fn a_function_returning_a_colour_declares_its_encoding_inside() {
        let declared: DeclaredType = serde_json::from_str(
            r#"{"parameters": [{"id": "p", "type": "Position2D"}], "returns": {"type": "Color", "space": "LinearSrgb", "alpha": "Premultiplied"}}"#,
        )
        .unwrap();
        let encoding = declared.encoding(DeclaredEncoding::default()).unwrap();
        assert_eq!(
            encoding.space,
            Some(DeclaredSpace::Color(ColorSpace::LinearSrgb))
        );
        assert!(declared.leaf_type(&encoding).unwrap().wrappers().with_alpha);
        let beside = DeclaredEncoding {
            alpha: Some(AlphaEncoding::Straight),
            ..DeclaredEncoding::default()
        };
        assert!(declared.encoding(beside).is_err());
    }

    #[test]
    fn a_function_declaring_its_value_type_is_refused() {
        assert!(
            read(r#"{"value_type": "Color", "parameters": [{"id": "p", "type": "Position2D"}]}"#)
                .is_err()
        );
    }

    #[test]
    fn it_round_trips() {
        for json in [
            r#""Number""#,
            r#"{"value_type":"Color","with_alpha":true}"#,
            r#"{"parameters":[{"id":"p","type":"Position2D"}],"returns":{"type":{"value_type":"SignedDistance"}}}"#,
        ] {
            let declared: DeclaredType = serde_json::from_str(json).unwrap();
            let written = serde_json::to_string(&declared).unwrap();
            let again: DeclaredType = serde_json::from_str(&written).unwrap();
            assert_eq!(again, declared, "{json}");
        }
    }
}
