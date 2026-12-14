//! A Brick's generic parameters (`generics: {T: "Interpolable"}`): the slots naming one (`type:
//! "T"`, `"KeyframeTable<T>"`, `slots::DeclaredType::generic`) take any ValueType its bound
//! admits, all the same one and in the same encoding at a placement, a wire of another ValueType
//! converted into it (a Time Point into Add, as a Number). A Brick is read for one
//! binding of its parameters, each slot naming one read in the encoding it is bound to
//! (`slots::DeclaredType::bound`), its code naming it as that encoding's WGSL type
//! (`compiler::GenericBindings`). Its interface is read for each bound's unbound ValueType
//! ([`slots::GenericBound::unbound_value_type`]), its slots naming a parameter marked generic
//! over it, and a placement binding it otherwise reads the Brick again for that binding
//! ([`super::Brick::graph`]).

use slots::{
    Encoding, Generic, GenericBound, GenericName, ParameterEncodings, default_code_encoding,
    unbound_generic,
};
use std::collections::BTreeMap;
use utils::Result;

/// The generic parameters a Brick declares, by name, with their bounds.
pub(super) type DeclaredGenerics = BTreeMap<GenericName, GenericBound>;

/// The encoding each of a Brick's generic parameters is read in, in one reading of it.
pub(super) type Bindings = ParameterEncodings;

/// Each of `declared` bound as `placed` binds it, else to its bound's unbound ValueType, in the
/// encoding a value set on it is read in. A user error for a binding its bound admits not, and for
/// one of a parameter `declared` lacks.
pub(super) fn bindings_of(declared: &DeclaredGenerics, placed: &Bindings) -> Result<Bindings> {
    if let Some(name) = (placed.keys()).find(|name| !declared.contains_key(*name)) {
        return Err(unbound_generic(name));
    }
    (declared.iter())
        .map(|(name, bound)| {
            let placed_encoding = placed.get(name).copied();
            let binding = Generic::new(name.clone(), *bound)
                .binding(placed_encoding.as_ref().map(Encoding::value_type))?;
            let encoding = match placed_encoding {
                Some(encoding) => encoding,
                None => default_code_encoding(binding)?,
            };
            Ok((name.clone(), encoding))
        })
        .collect()
}

/// What `bindings` binds `name` to: a user error for a parameter the Brick declares not.
pub(super) fn binding_of(bindings: &Bindings, name: &GenericName) -> Result<Encoding> {
    (bindings.get(name).copied()).ok_or_else(|| unbound_generic(name))
}

/// The parameter `name` of `declared`, with its bound: what a slot naming it is generic over.
pub(super) fn generic_named(declared: &DeclaredGenerics, name: &GenericName) -> Result<Generic> {
    let bound = (declared.get(name)).ok_or_else(|| unbound_generic(name))?;
    Ok(Generic::new(name.clone(), *bound))
}

/// Whether `binding_of` it, a placement's, binds a parameter otherwise than `bindings`.
pub(super) fn is_bound_otherwise_by(
    bindings: &Bindings,
    binding_of: impl Fn(&GenericName) -> Option<Encoding>,
) -> bool {
    (bindings.iter())
        .any(|(name, binding)| binding_of(name).is_some_and(|placed| placed != *binding))
}
