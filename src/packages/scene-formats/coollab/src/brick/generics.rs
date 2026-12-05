//! A Brick's generic parameters (`generics: {T: "Interpolable"}`): the slots naming one (`type:
//! "T"`, `"KeyframeTable<T>"`) take any ValueType its bound admits, all the same one at a
//! placement. A Brick is read for one binding of its parameters: its json5 block with each
//! parameter's name written as the ValueType it is bound to, its code naming it as that
//! ValueType's WGSL type (`compiler::GenericBindings`). Its interface is read for the bound's
//! unbound ValueType ([`slots::GenericBound::unbound_value_type`]), its slots naming a parameter
//! marked generic over it, and a placement binding it to another ValueType reads the Brick again
//! for that binding ([`super::Brick::graph`]).

use serde_json::Value as Json;
use slots::{
    Encoding, Generic, GenericBound, GenericName, LeafType, ValueType, working_shader_encoding,
};
use std::collections::{BTreeMap, BTreeSet};
use utils::{OptionExt, Result, ResultExt, user_error};

/// The generic parameters a Brick declares, and how one reading of it binds them.
#[derive(Clone, Debug, Default)]
pub(super) struct BrickGenerics {
    pub(super) declared: Vec<Generic>,
    /// The ValueType each is read as.
    pub(super) bindings: BTreeMap<GenericName, ValueType>,
    /// The id of each input, and each output, naming one, and the one it names.
    pub(super) inputs: BTreeMap<String, Generic>,
    pub(super) outputs: BTreeMap<String, Generic>,
}

impl BrickGenerics {
    /// Whether `bindings`, a placement's, binds a parameter to another ValueType than this
    /// reading does.
    pub(super) fn is_bound_otherwise_by(
        &self,
        binding_of: impl Fn(&GenericName) -> Option<ValueType>,
    ) -> bool {
        (self.declared.iter()).any(|generic| {
            binding_of(&generic.name)
                .is_some_and(|binding| self.bindings.get(&generic.name) != Some(&binding))
        })
    }
}

/// Writes each generic parameter `declaration` - the json5 block - declares as the ValueType
/// `bindings` binds it to, else its bound's unbound one, in the types of its inputs and outputs;
/// a colour read as a shader works on it, as `slots::GenericBound::Interpolable` binds it.
/// A user error for a binding the bound admits not, and a slot naming two parameters.
pub(super) fn bind_generics(
    declaration: &mut Json,
    bindings: &BTreeMap<GenericName, ValueType>,
) -> Result<BrickGenerics> {
    let declared: BTreeMap<GenericName, GenericBound> = match declaration.get("generics") {
        Some(generics) => serde_json::from_value(generics.clone())
            .context("reading its `generics`")
            .fix(r#"declare each parameter with its bound: `generics: {T: "Interpolable"}`"#)?,
        None => BTreeMap::new(),
    };
    let mut generics = BrickGenerics::default();
    for (name, bound) in declared {
        let binding = match bindings.get(&name) {
            Some(binding) => *binding,
            None => bound.unbound_value_type(),
        };
        if !bound.admits(binding) {
            return Err(user_error!(
                "`{name}` is bound to a {}, which is not {}",
                binding.label(),
                bound.label()
            ));
        }
        generics.bindings.insert(name.clone(), binding);
        generics.declared.push(Generic::new(name, bound));
    }
    if generics.declared.is_empty() {
        return Ok(generics);
    }
    let written: BTreeMap<String, (Generic, String, WorkingEncoding)> = (generics.declared.iter())
        .map(|generic| {
            let binding = generics.bindings[&generic.name];
            let name = serde_json::to_value(binding)?
                .as_str()
                .map(str::to_owned)
                .with_internal_context(|| format!("{binding:?} is written as no name"))?;
            Ok((
                generic.name.to_string(),
                (generic.clone(), name, working_encoding(binding)?),
            ))
        })
        .collect::<Result<_>>()?;
    for (key, named) in [
        ("inputs", &mut generics.inputs),
        ("outputs", &mut generics.outputs),
    ] {
        let Some(Json::Array(slots)) = declaration.get_mut(key) else {
            continue;
        };
        for slot in slots {
            let mut found = BTreeSet::new();
            substitute_slot(slot, &written, &mut found);
            let id = (slot.get("id").and_then(Json::as_str))
                .or_else(|| slot.get("role").and_then(Json::as_str))
                .unwrap_or_default()
                .to_owned();
            let mut found = found.into_iter();
            if let Some(first) = found.next() {
                if let Some(second) = found.next() {
                    return Err(user_error!(
                        "`{id}` names two generic parameters, `{first}` and `{second}`"
                    )
                    .fix("name a single one in each input and output"));
                }
                named.insert(id, written[&first].0.clone());
            }
        }
    }
    Ok(generics)
}

/// Writes the parameters of `written` (by name: the parameter, its binding's name, whether it is
/// a colour) in the `type` of `slot` - an input's or an output's object - collecting in `found`
/// the names of those it names.
fn substitute_slot(
    slot: &mut Json,
    written: &BTreeMap<String, (Generic, String, WorkingEncoding)>,
    found: &mut BTreeSet<String>,
) {
    let Json::Object(object) = slot else {
        return;
    };
    let encoding = (object.get("type").and_then(Json::as_str))
        .and_then(|name| written.get(name))
        .map(|(_, _, encoding)| encoding.clone())
        .unwrap_or_default();
    if let Some(declared) = object.get_mut("type") {
        substitute_type(declared, written, found);
    }
    for (key, value) in encoding {
        object.entry(key).or_insert(value);
    }
}

/// What a declaration writes beside a type, by key, to read it in an encoding (`space`, `alpha`,
/// `unit`).
type WorkingEncoding = Vec<(&'static str, Json)>;

/// What a declaration writes beside a ValueType a parameter is bound to, so that its code reads it
/// as a shader works on it (`slots::working_shader_encoding`): a colour linear and premultiplied,
/// an angle in radians, a 3D direction in the scene's frame. Nothing for a ValueType of no choice.
fn working_encoding(binding: ValueType) -> Result<WorkingEncoding> {
    let leaf = match binding.is_color() {
        true => LeafType::single(binding).with_alpha(),
        false => LeafType::single(binding),
    };
    Ok(match working_shader_encoding(&leaf)? {
        Encoding::Color { space, alpha, .. } => {
            vec![("space", written(space)?), ("alpha", written(alpha)?)]
        }
        Encoding::Radiance { alpha, .. } => vec![("alpha", written(alpha)?)],
        Encoding::Angle { unit, .. } | Encoding::Rotation2D { unit, .. } => {
            vec![("unit", written(unit)?)]
        }
        Encoding::Direction3D { space, .. } => vec![("space", written(space)?)],
        _ => Vec::new(),
    })
}

/// `value` as a declaration writes it.
fn written(value: impl serde::Serialize) -> Result<Json> {
    serde_json::to_value(value).internal_context("writing an encoding in a declaration")
}

/// [`substitute_slot`] in a type: a name, or a function's object of `parameters` and `returns`.
fn substitute_type(
    declared: &mut Json,
    written: &BTreeMap<String, (Generic, String, WorkingEncoding)>,
    found: &mut BTreeSet<String>,
) {
    match declared {
        Json::String(name) => {
            if let Some(substituted) = substitute_name(name, written, found) {
                *name = substituted;
            }
        }
        Json::Object(function) => {
            if let Some(Json::Array(parameters)) = function.get_mut("parameters") {
                for parameter in parameters {
                    substitute_slot(parameter, written, found);
                }
            }
            let returned = match function.get_mut("returns") {
                Some(Json::String(name)) => {
                    let encoding = (written.get(name.as_str()))
                        .map(|(_, _, encoding)| encoding.clone())
                        .unwrap_or_default();
                    (substitute_name(name, written, found)).map(|substituted| {
                        if encoding.is_empty() {
                            return Json::String(substituted);
                        }
                        let mut returned = serde_json::Map::new();
                        returned.insert("type".to_owned(), Json::String(substituted));
                        for (key, value) in encoding {
                            returned.insert(key.to_owned(), value);
                        }
                        Json::Object(returned)
                    })
                }
                Some(returns @ Json::Object(_)) => {
                    substitute_slot(returns, written, found);
                    None
                }
                Some(_) | None => None,
            };
            if let Some(returned) = returned {
                function.insert("returns".to_owned(), returned);
            }
        }
        _ => {}
    }
}

/// `name` with the parameter it names written as its binding: `T`, or the parameter of a named
/// Table (`KeyframeTable<T>`). `None` for a name naming none.
fn substitute_name(
    name: &str,
    written: &BTreeMap<String, (Generic, String, WorkingEncoding)>,
    found: &mut BTreeSet<String>,
) -> Option<String> {
    if let Some((_, binding, _)) = written.get(name) {
        found.insert(name.to_owned());
        return Some(binding.clone());
    }
    let (table, parameter) = name.strip_suffix('>')?.split_once('<')?;
    let (_, binding, _) = written.get(parameter)?;
    found.insert(parameter.to_owned());
    Some(format!("{table}<{binding}>"))
}
