//! A Brick's generic parameters (`generics: {T: "Interpolable"}`): the slots naming one (`type:
//! "T"`, `"KeyframeTable<T>"`, `slots::DeclaredType::generic`) take any ValueType its bound
//! admits, all the same one at a placement. A Brick is read for one binding of its parameters,
//! each slot naming one read as the ValueType it is bound to (`slots::DeclaredType::bound`), its
//! code naming it as that ValueType's WGSL type (`compiler::GenericBindings`). Its interface is
//! read for each bound's unbound ValueType ([`slots::GenericBound::unbound_value_type`]), its slots
//! naming a parameter marked generic over it, and a placement binding it to another ValueType
//! reads the Brick again for that binding ([`super::Brick::graph`]).

use slots::{Generic, GenericBound, GenericName, ValueType, unbound_generic};
use std::collections::BTreeMap;
use utils::{Result, user_error};

/// The generic parameters a Brick declares, by name, with their bounds.
pub(super) type DeclaredGenerics = BTreeMap<GenericName, GenericBound>;

/// The ValueType each of a Brick's generic parameters is read as, in one reading of it.
pub(super) type Bindings = BTreeMap<GenericName, ValueType>;

/// Each of `declared` bound as `placed` binds it, else to its bound's unbound ValueType. A user
/// error for a binding its bound admits not, and for one of a parameter `declared` lacks.
pub(super) fn bindings_of(declared: &DeclaredGenerics, placed: &Bindings) -> Result<Bindings> {
    if let Some(name) = (placed.keys()).find(|name| !declared.contains_key(*name)) {
        return Err(unbound_generic(name));
    }
    (declared.iter())
        .map(|(name, bound)| {
            let binding = (placed.get(name).copied()).unwrap_or_else(|| bound.unbound_value_type());
            if !bound.admits(binding) {
                return Err(user_error!(
                    "`{name}` is bound to a {}, which is not {}",
                    binding.label(),
                    bound.label()
                ));
            }
            Ok((name.clone(), binding))
        })
        .collect()
}

/// What `bindings` binds `name` to: a user error for a parameter the Brick declares not.
pub(super) fn binding_of(bindings: &Bindings, name: &GenericName) -> Result<ValueType> {
    (bindings.get(name).copied()).ok_or_else(|| unbound_generic(name))
}

/// The parameter `name` of `declared`, with its bound: what a slot naming it is generic over.
pub(super) fn generic_named(declared: &DeclaredGenerics, name: &GenericName) -> Result<Generic> {
    let bound = (declared.get(name)).ok_or_else(|| unbound_generic(name))?;
    Ok(Generic::new(name.clone(), *bound))
}

/// Whether `binding_of` it, a placement's, binds a parameter to another ValueType than `bindings`.
pub(super) fn is_bound_otherwise_by(
    bindings: &Bindings,
    binding_of: impl Fn(&GenericName) -> Option<ValueType>,
) -> bool {
    (bindings.iter())
        .any(|(name, binding)| binding_of(name).is_some_and(|placed| placed != *binding))
}
