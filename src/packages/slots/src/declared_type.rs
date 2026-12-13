//! A type as a file declares it, by hand: a ValueType's name for one value (`"Length"`), the
//! object of a [`LeafType`] for a wrapped one (`{value_type: "Color", with_alpha: true}`), or a
//! function, `{parameters: ["Position2D"], returns: "SignedDistance"}`, what it
//! returns declared with the encoding its code computes it in when it has a choice
//! (`returns: {type: "Color", space: "linear_srgb", alpha: "Premultiplied"}`). A ValueType may be
//! named without its dimension (`"Direction"`, a [`crate::ValueTypeFamily`]) - a single value's,
//! a parameter's, what a function returns - which each dimension reads as its own. A named Table
//! is written by its name and its parameter: `"KeyframeTable<Color>"` ([`NamedTable`]). A scene
//! declaring generic parameters names one as a type (`"T"`) or as a named Table's parameter
//! (`"KeyframeTable<T>"`), each read once a placement binds it ([`DeclaredType::bound`]).

use crate::{
    AlphaEncoding, DeclaredEncoding, DeclaredValueType, Dimension, Encoding, Form, GenericName,
    LeafType, NamedTable, Parameters, ValueType, ValueTypeFamily, Wrappers,
};
use serde::Deserialize;
use utils::{Result, ResultExt, unsupported_error, user_error};

/// A type a file declares ([`Self::leaf_type`]).
// TODO(Bricks) Read as a shape, then converted, as `SimulationFunction` is (`NameOrObject`): read
// through a JSON value, its errors lose their json5 line, and its `try_from` keeps only an error's
// message.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(try_from = "serde_json::Value")]
pub enum DeclaredType {
    /// One value, maybe wrapped, or a list.
    Value(DeclaredLeaf),
    Function(DeclaredFunction),
    /// A Table known by its name (`"KeyframeTable<Color>"`, `"KeyframeTable<T>"`).
    Table(DeclaredTable),
    /// One value of a generic parameter of its scene (`"T"`), which each placement binds.
    Generic(GenericName),
}

/// A Table known by its name, as a file declares it: its parameter maybe a generic one.
#[derive(Clone, Debug, PartialEq)]
pub enum DeclaredTable {
    KeyframeTable(TypeArgument),
}

/// A type parameter as a file writes it: a ValueType, or a generic parameter of its scene.
#[derive(Clone, Debug, PartialEq)]
pub enum TypeArgument {
    ValueType(ValueType),
    Generic(GenericName),
}

/// A leaf type a file declares, its ValueType maybe named without its dimension.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeclaredLeaf {
    pub value_type: DeclaredValueType,
    pub list: bool,
    pub wrappers: Wrappers,
}

/// A function as a file declares it.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeclaredFunction {
    /// Each parameter's ValueType, maybe named without its dimension: `["Position"]`. A parameter
    /// has no name: its code names its own.
    #[serde(deserialize_with = "declared_parameters")]
    pub parameters: Vec<DeclaredValueType>,
    pub returns: DeclaredValue,
}

/// A function's parameters as a file declares them: each a ValueType's name, or, as
/// 2.0.0-alpha.2 wrote them, an object naming it, `{id: "p", type: "Position2D"}`, its id dropped.
fn declared_parameters<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Vec<DeclaredValueType>, D::Error> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Named {
        #[serde(rename = "id")]
        _id: String,
        #[serde(rename = "type")]
        value_type: DeclaredValueType,
    }
    let declared = Vec::<serde_json::Value>::deserialize(deserializer)?;
    (declared.into_iter())
        .map(|parameter| match parameter {
            serde_json::Value::String(name) => DeclaredValueType::from_name(&name),
            named => serde_json::from_value::<Named>(named)
                .map(|named| named.value_type)
                .map_err(utils::Error::from),
        })
        .collect::<Result<_>>()
        .map_err(serde::de::Error::custom)
}

/// A value as a file declares it where it is no slot: what a function returns. Its encoding sits
/// beside its type, as a slot's does.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(try_from = "serde_json::Value")]
pub struct DeclaredValue {
    pub declared_leaf: DeclaredLeaf,
    pub encoding: DeclaredEncoding,
}

impl DeclaredType {
    /// The type it declares in `dimension`, a colour declaring an alpha having one. `encoding`,
    /// what the slot declaring it declares beside it, is read for a single value only: a
    /// function's returned value declares its own, inside.
    pub fn leaf_type(&self, encoding: &DeclaredEncoding, dimension: Dimension) -> Result<LeafType> {
        match self {
            DeclaredType::Value(leaf) => {
                Ok(encoding.with_implied_alpha(leaf.in_dimension(dimension)?))
            }
            DeclaredType::Function(function) => {
                let parameters = (function.parameters.iter())
                    .map(|parameter| parameter.in_dimension(dimension))
                    .collect();
                let parameters = Parameters::new(parameters).context("in its `parameters`")?;
                Ok((function.returns.leaf_type(dimension)?).in_form(Form::Function { parameters }))
            }
            DeclaredType::Table(table) => Err(user_error!(
                "a {} is read as a Table, no leaf",
                table.label()
            )),
            DeclaredType::Generic(name) => Err(unbound_generic(name)),
        }
    }

    /// The generic parameter it names, as a value's type or as a named Table's parameter.
    pub fn generic(&self) -> Option<&GenericName> {
        match self {
            DeclaredType::Generic(name) => Some(name),
            DeclaredType::Table(table) => table.argument().generic(),
            DeclaredType::Value(_) | DeclaredType::Function(_) => None,
        }
    }

    /// It and `beside`, the encoding declared beside it, once the generic parameter it names is
    /// bound to the encoding `binding_of` it: a value of its ValueType, read in it, which every
    /// slot of the parameter shares; a named Table of that ValueType. As it is where it names
    /// none. A user error on a value of a parameter declaring an encoding beside it, which only
    /// its binding knows.
    pub fn bound(
        &self,
        beside: DeclaredEncoding,
        binding_of: impl Fn(&GenericName) -> Result<Encoding>,
    ) -> Result<(DeclaredType, DeclaredEncoding)> {
        match self {
            DeclaredType::Generic(name) => {
                if beside != DeclaredEncoding::default() {
                    return Err(user_error!(
                        "it declares {} beside `{name}`",
                        DeclaredEncoding::keys_listed()
                    )
                    .fix(format!(
                        "remove them: its code reads `{name}` in the encoding every slot of `{name}` shares"
                    )));
                }
                let binding = binding_of(name)?;
                let leaf = DeclaredLeaf::single(binding.value_type());
                let wrappers = LeafType::holding(&binding, Form::Value).wrappers();
                Ok((
                    DeclaredType::Value(DeclaredLeaf { wrappers, ..leaf }),
                    DeclaredEncoding::nearest_to(&binding),
                ))
            }
            DeclaredType::Table(table) if let Some(name) = table.argument().generic() => {
                if beside != DeclaredEncoding::default() {
                    return Err(user_error!(
                        "it declares {} beside `{}`",
                        DeclaredEncoding::keys_listed(),
                        table.label()
                    )
                    .fix(format!(
                        "remove them: its code reads its values in the encoding every slot of `{name}` shares"
                    )));
                }
                let binding = binding_of(name)?;
                let argument = TypeArgument::ValueType(binding.value_type());
                Ok((
                    DeclaredType::Table(table.with_argument(argument)),
                    DeclaredEncoding::nearest_to(&binding),
                ))
            }
            DeclaredType::Value(_) | DeclaredType::Function(_) | DeclaredType::Table(_) => {
                Ok((self.clone(), beside))
            }
        }
    }

    /// The encoding declared for its value, in no dimension yet: a function's returned value's,
    /// else `beside`, what the slot declares beside its type. [`Self::encoding`] completes it.
    pub fn declared_encoding<'a>(&'a self, beside: &'a DeclaredEncoding) -> &'a DeclaredEncoding {
        match self {
            DeclaredType::Function(function) => &function.returns.encoding,
            DeclaredType::Value(_) | DeclaredType::Table(_) | DeclaredType::Generic(_) => beside,
        }
    }

    /// The encoding its code reads or computes a value of it in, in `dimension`: `beside`, what
    /// the slot declares beside its type, for a single value; what a function declares it returns.
    /// A user error on a function's slot declaring one beside its type.
    pub fn encoding(
        &self,
        beside: DeclaredEncoding,
        dimension: Dimension,
    ) -> Result<DeclaredEncoding> {
        match self {
            DeclaredType::Value(leaf) => Ok(leaf.encoding_in(beside, dimension)),
            DeclaredType::Table(_) => Ok(beside),
            DeclaredType::Generic(name) => Err(unbound_generic(name)),
            DeclaredType::Function(function) => {
                if beside != DeclaredEncoding::default() {
                    return Err(user_error!(
                        "it declares {} beside a function's type",
                        DeclaredEncoding::keys_listed()
                    )
                    .fix(r#"declare them with what the function returns: `returns: {type: "Color", space: "linear_srgb", alpha: "Premultiplied"}`"#));
                }
                let returns = &function.returns;
                Ok(returns
                    .declared_leaf
                    .encoding_in(returns.encoding.clone(), dimension))
            }
        }
    }

    /// The family its single value is named by, without its dimension; `None` for a ValueType
    /// named with it, and for a function.
    pub fn family(&self) -> Option<ValueTypeFamily> {
        match self {
            DeclaredType::Value(DeclaredLeaf {
                value_type: DeclaredValueType::Family(family),
                ..
            }) => Some(*family),
            DeclaredType::Value(_)
            | DeclaredType::Function(_)
            | DeclaredType::Table(_)
            | DeclaredType::Generic(_) => None,
        }
    }

    /// Whether it names a ValueType without its dimension - its value's, a parameter's, what it
    /// returns - which makes it differ from one dimension to the other.
    pub fn follows_dimension(&self) -> bool {
        (self.named_value_types().iter())
            .any(|declared| matches!(declared, DeclaredValueType::Family(_)))
    }

    /// A user error for one naming both a family and a member of a family with its dimension: in
    /// the other dimension, the two would disagree. Read only once verified so.
    fn verify_dimension_naming(&self) -> Result<()> {
        if !self.follows_dimension() {
            return Ok(());
        }
        let exact_family_member =
            (self.named_value_types().into_iter()).find_map(|declared| match declared {
                DeclaredValueType::Exact(value_type) => value_type.family().map(|_| value_type),
                DeclaredValueType::Family(_) | DeclaredValueType::ColorSpace => None,
            });
        if let Some(exact) = exact_family_member {
            return Err(user_error!(
                "it names a ValueType without its dimension beside a {}",
                exact.label()
            )
            .fix("name every ValueType of a dimension without it, or all of them with it"));
        }
        Ok(())
    }

    /// The ValueTypes it names: its value's, or a function's parameters' and what it returns.
    fn named_value_types(&self) -> Vec<DeclaredValueType> {
        match self {
            DeclaredType::Value(leaf) => vec![leaf.value_type],
            DeclaredType::Function(function) => (function.parameters.iter())
                .copied()
                .chain([function.returns.declared_leaf.value_type])
                .collect(),
            DeclaredType::Table(table) => match table.argument() {
                TypeArgument::ValueType(value_type) => vec![DeclaredValueType::Exact(*value_type)],
                TypeArgument::Generic(_) => Vec::new(),
            },
            DeclaredType::Generic(_) => Vec::new(),
        }
    }
}

impl DeclaredTable {
    /// What the user reads it as: `KeyframeTable<Color>`, `KeyframeTable<T>`.
    pub fn label(&self) -> String {
        let parameter = match self.argument() {
            TypeArgument::ValueType(value_type) => value_type.label().to_owned(),
            TypeArgument::Generic(name) => name.to_string(),
        };
        format!("{}<{parameter}>", NamedTable::KEYFRAME_TABLE)
    }

    /// Its type parameter.
    pub fn argument(&self) -> &TypeArgument {
        match self {
            DeclaredTable::KeyframeTable(argument) => argument,
        }
    }

    /// The same Table, of the parameter `argument`.
    pub fn with_argument(&self, argument: TypeArgument) -> Self {
        match self {
            DeclaredTable::KeyframeTable(_) => DeclaredTable::KeyframeTable(argument),
        }
    }

    /// The Table it names. A user error where its parameter is a generic one, left unbound.
    pub fn named(&self) -> Result<NamedTable> {
        let value_type = match self.argument() {
            TypeArgument::ValueType(value_type) => *value_type,
            TypeArgument::Generic(name) => return Err(unbound_generic(name)),
        };
        Ok(match self {
            DeclaredTable::KeyframeTable(_) => NamedTable::KeyframeTable(value_type),
        })
    }
}

impl TypeArgument {
    /// The generic parameter it names, if any.
    pub fn generic(&self) -> Option<&GenericName> {
        match self {
            TypeArgument::Generic(name) => Some(name),
            TypeArgument::ValueType(_) => None,
        }
    }
}

/// The error for a generic parameter read before anything binds it: one its file declares not (a
/// misspelt ValueType reads as one).
pub fn unbound_generic(name: &GenericName) -> utils::Error {
    user_error!("`{name}` is neither a ValueType nor a generic parameter it declares").fix(format!(
        r#"write a ValueType's name, or declare `{name}` with its bound: `generics: {{{name}: "Interpolable"}}`"#
    ))
}

impl DeclaredLeaf {
    /// One value of `value_type`, unwrapped.
    pub fn single(value_type: ValueType) -> Self {
        Self {
            value_type: DeclaredValueType::Exact(value_type),
            list: false,
            wrappers: Wrappers::NONE,
        }
    }

    pub fn in_dimension(&self, dimension: Dimension) -> Result<LeafType> {
        let form = if self.list { Form::List } else { Form::Value };
        LeafType::new(self.value_type.in_dimension(dimension), form, self.wrappers)
    }

    /// `declared`, as it reads a value of it in `dimension`: a direction named without its
    /// dimension declares the frame a 3D one is read in, which a 2D one has not; a rotation the
    /// unit a 2D one is read in, which a 3D one, a quaternion, has not.
    fn encoding_in(&self, declared: DeclaredEncoding, dimension: Dimension) -> DeclaredEncoding {
        match (self.value_type, dimension) {
            (DeclaredValueType::Family(ValueTypeFamily::Direction), Dimension::Two) => {
                DeclaredEncoding {
                    frame: None,
                    ..declared
                }
            }
            (DeclaredValueType::Family(ValueTypeFamily::Rotation), Dimension::Three) => {
                DeclaredEncoding {
                    unit: None,
                    ..declared
                }
            }
            _ => declared,
        }
    }
}

impl DeclaredValue {
    /// Its type in `dimension`, a colour declaring an alpha having one.
    pub fn leaf_type(&self, dimension: Dimension) -> Result<LeafType> {
        Ok((self.encoding).with_implied_alpha(self.declared_leaf.in_dimension(dimension)?))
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
        let declared = if declared.get("returns").is_some() {
            DeclaredType::Function(serde_json::from_value(declared)?)
        } else if let Some(table) = declared.as_str().and_then(declared_table) {
            DeclaredType::Table(table?)
        } else if let Some(generic) = declared.as_str().and_then(generic_name) {
            DeclaredType::Generic(generic)
        } else {
            DeclaredType::Value(leaf_of(declared)?)
        };
        declared.verify_dimension_naming()?;
        Ok(declared)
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
        if declared_leaf.list {
            return Err(user_error!("a function returns a list").fix("return one value"));
        }
        Ok(Self {
            declared_leaf,
            encoding: parts.encoding,
        })
    }
}

/// The named Table `name` writes (`KeyframeTable<Color>`, `KeyframeTable<T>`); `None` for a name
/// of no named Table. A user error on a parameter that is neither a ValueType's name nor one a
/// generic parameter could have.
fn declared_table(name: &str) -> Option<Result<DeclaredTable>> {
    let parameter = (name
        .strip_prefix(NamedTable::KEYFRAME_TABLE)?
        .strip_prefix('<')?)
    .strip_suffix('>')?;
    let argument = match DeclaredValueType::from_name(parameter) {
        Ok(DeclaredValueType::Exact(value_type)) => Ok(TypeArgument::ValueType(value_type)),
        Ok(DeclaredValueType::Family(family)) => Err(user_error!(
            "a KeyframeTable of a `{family}`, named without its dimension"
        )
        .fix("name its ValueType with its dimension")),
        Ok(DeclaredValueType::ColorSpace) => {
            Err(unsupported_error!("a KeyframeTable of colour spaces"))
        }
        Err(error) => match generic_name(parameter) {
            Some(generic) => Ok(TypeArgument::Generic(generic)),
            None => Err(error.context(format!("in `{name}`"))),
        },
    };
    Some(argument.map(DeclaredTable::KeyframeTable))
}

/// The generic parameter `name` names: `None` for a ValueType's name, and for a name no generic
/// parameter could have.
fn generic_name(name: &str) -> Option<GenericName> {
    if DeclaredValueType::from_name(name).is_ok() {
        return None;
    }
    GenericName::new(name).ok()
}

/// A ValueType's name, or a [`LeafType`]'s object. A user error for a function's.
fn leaf_of(declared: serde_json::Value) -> Result<DeclaredLeaf> {
    if declared.is_string() {
        return Ok(DeclaredLeaf {
            value_type: serde_json::from_value(declared)?,
            list: false,
            wrappers: Wrappers::NONE,
        });
    }
    let parts: DeclaredLeafObject = serde_json::from_value(declared)?;
    if parts.parameters.is_some() {
        return Err(user_error!("a function's type declares its `value_type`").fix(
            r#"declare what it returns instead: `{parameters: ["Position2D"], returns: "SignedDistance"}`"#,
        ));
    }
    Ok(DeclaredLeaf {
        value_type: parts.value_type,
        list: parts.list,
        wrappers: Wrappers {
            with_alpha: parts.with_alpha,
            maybe_infinite: parts.maybe_infinite,
            optional: parts.optional,
        },
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeclaredLeafObject {
    value_type: DeclaredValueType,
    /// Refused: a function declares what it returns.
    #[serde(default)]
    parameters: Option<serde_json::Value>,
    #[serde(default)]
    list: bool,
    #[serde(default)]
    with_alpha: bool,
    #[serde(default)]
    maybe_infinite: bool,
    #[serde(default)]
    optional: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeclaredValueObject {
    #[serde(rename = "type")]
    value_type: serde_json::Value,
    #[serde(flatten)]
    encoding: DeclaredEncoding,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ColorSpaceId, DeclaredSpace};

    fn read(json: &str) -> Result<LeafType> {
        let declared: DeclaredType = serde_json::from_str(json)?;
        declared.leaf_type(&DeclaredEncoding::default(), Dimension::Two)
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
            r#"{"parameters": ["Position2D"], "returns": "SignedDistance"}"#,
        )
        .unwrap();
        assert!(shape.form().is_function_of(ValueType::Position2D));
        assert_eq!(*shape.value_type(), ValueType::SignedDistance);
    }

    /// What it returns declares its encoding beside its type, an alpha giving a colour one.
    #[test]
    fn a_function_returning_a_colour_declares_its_encoding_inside() {
        let declared: DeclaredType = serde_json::from_str(
            r#"{"parameters": ["Position2D"], "returns": {"type": "Color", "space": "linear_srgb", "alpha": "Premultiplied"}}"#,
        )
        .unwrap();
        let two = Dimension::Two;
        let encoding = declared.encoding(DeclaredEncoding::default(), two).unwrap();
        assert_eq!(
            encoding.space,
            Some(DeclaredSpace::Literal(ColorSpaceId::LinearSrgb))
        );
        assert!(
            declared
                .leaf_type(&encoding, two)
                .unwrap()
                .wrappers()
                .with_alpha
        );
        let beside = DeclaredEncoding {
            alpha: Some(AlphaEncoding::Straight),
            ..DeclaredEncoding::default()
        };
        assert!(declared.encoding(beside, two).is_err());
    }

    #[test]
    fn a_function_declaring_its_value_type_is_refused() {
        assert!(
            read(r#"{"value_type": "Color", "parameters": ["Position2D"]}"#)
                .is_err()
        );
    }

    /// A ValueType named without its dimension is each dimension's own, a direction's frame a 3D
    /// one's only.
    #[test]
    fn a_family_follows_the_dimension() {
        let declared: DeclaredType = serde_json::from_str(r#""Direction""#).unwrap();
        let framed = DeclaredEncoding {
            frame: Some(crate::CoordinateFrame::World),
            ..DeclaredEncoding::default()
        };
        let in_dimension = |dimension| {
            let encoding = declared.encoding(framed.clone(), dimension).unwrap();
            let leaf = declared.leaf_type(&encoding, dimension).unwrap();
            (*leaf.value_type(), encoding.frame.is_some())
        };
        assert_eq!(
            in_dimension(Dimension::Two),
            (ValueType::Direction2D, false)
        );
        assert_eq!(
            in_dimension(Dimension::Three),
            (ValueType::Direction3D, true)
        );
    }
}
