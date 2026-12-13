//! Which inputs of a scene passed as a function take the parameters its reader calls it with:
//! the one rule every function input matches by, whatever the scene's format. The scene's other
//! inputs keep what they are wired or set to.

use crate::matching::{Ties, TypeRank, match_by_role_then_rank};
use crate::{
    Arriving, BoundTypes, Carrier, Form, InputSlot, InputSlotContract, Interface, Signature,
    SlotId, SlotType, UnplugSourceInput, UsersWires,
};
use std::cell::RefCell;
use std::collections::HashMap;
use utils::{Error, unsupported_error, user_error};

/// Why a scene cannot be passed as the function a reader's signature calls. A parameter has no
/// name: an error names it by its type, which tells it apart unless two share one.
#[derive(Clone, PartialEq, Debug)]
pub enum Blocked {
    /// None of its inputs takes the parameter of type `parameter_type`.
    NoInputFor { parameter_type: SlotType },
    /// Its input `input` plays the role of the parameter of type `parameter_type` but does not
    /// take it.
    Mistyped {
        parameter_type: SlotType,
        input: SlotId,
    },
    /// The user wired into `input`, which would take the parameter of type `parameter_type` as
    /// its argument.
    Wired {
        parameter_type: SlotType,
        input: SlotId,
    },
    /// `input`, which would take the parameter of type `parameter_type`, cannot be an argument.
    NotAnArgument {
        parameter_type: SlotType,
        input: SlotId,
        why: NotAnArgument,
    },
}

/// Whether an input can take the argument of a function its scene is passed as
/// ([`InputSlot::argument_use`], [`InputSlotContract::argument_use_by_type`]).
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ArgumentUse {
    Argument,
    Refused(NotAnArgument),
}

/// Why an input cannot take the argument of a function its scene is passed as.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum NotAnArgument {
    /// Its scene reads it as data, computed before any point is: no code a reader calls per point
    /// can give it. `by` names what of its scene reads it so, where its scene says: a graph's
    /// UiNode (a particle system, a bake).
    ReadAsData { by: Option<String> },
    /// It takes more than one value: an image, a function, a Table.
    NotOneValue,
    /// Nothing its scene gives depends on it: there is no function of it to pass.
    Unused,
    /// Read by code, but its format cannot yet call that code at an argument: an ISF's value
    /// input, whose shader is called once per point with its value.
    NotYetSupportedByItsFormat,
}

impl Interface {
    /// The inputs taking the arguments of `signature`, in its order, as
    /// [`Signature::inputs_matching_parameters_in`] picks them; blocked where one of them is an
    /// input the user wired, in `users_wires`, or one that cannot be an argument
    /// ([`InputSlot::argument_use`]).
    pub fn arguments_for(
        &self,
        signature: &Signature,
        users_wires: &UsersWires,
    ) -> Result<Vec<&InputSlot>, Blocked> {
        let arguments = signature.inputs_matching_parameters_in(self)?;
        for (input, parameter) in arguments.iter().zip(&signature.inputs) {
            let (parameter_type, id) = (parameter.slot_type(), input.contract.id.clone());
            if users_wires.contains(&id) {
                return Err(Blocked::Wired {
                    parameter_type,
                    input: id,
                });
            }
            match input.argument_use() {
                ArgumentUse::Refused(why) => {
                    return Err(Blocked::NotAnArgument {
                        parameter_type,
                        input: id,
                        why,
                    });
                }
                ArgumentUse::Argument => {}
            }
        }
        Ok(arguments)
    }
}

impl InputSlotContract {
    /// Whether it can take the argument of a function its scene is passed as, as far as its type
    /// tells: an input of one value its scene's code reads, which a reader's code then passes per
    /// point. Its scene's format may know better ([`InputSlot::argument_use`]).
    pub fn argument_use_by_type(&self) -> ArgumentUse {
        let mut leaves = self.leaves().peekable();
        if leaves.peek().is_none() {
            return ArgumentUse::Refused(NotAnArgument::NotOneValue);
        }
        for leaf in leaves {
            if *leaf.slot_type.form() != Form::Value {
                return ArgumentUse::Refused(NotAnArgument::NotOneValue);
            }
            if leaf.carrier() != Carrier::Code {
                return ArgumentUse::Refused(NotAnArgument::ReadAsData { by: None });
            }
        }
        ArgumentUse::Argument
    }
}

impl Signature {
    /// The input of `candidate` each of its parameters is passed into, in its order
    /// ([`match_by_role_then_rank`]): per parameter, the input playing its role; else the input
    /// taking its type at the best [`TypeRank`]. Ties go to the candidate's main inputs - those
    /// playing an archetype's input part, a Sine's `x` - then to its other inputs in declaration
    /// order: the author of the scene chose both, while refusing a scene whose inputs share a type
    /// would leave most scenes unpassable.
    pub(crate) fn inputs_matching_parameters_in<'a>(
        &self,
        candidate: &'a Interface,
    ) -> Result<Vec<&'a InputSlot>, Blocked> {
        // The main inputs first - those playing its archetype's input parts; with no archetype,
        // none - then every other positional one: the order ties are broken in.
        let main_inputs = match candidate.archetype() {
            Some(_) => candidate.main_inputs(),
            None => Vec::new(),
        };
        let is_main = |input: &InputSlot| {
            (main_inputs.iter()).any(|main| main.contract.id == input.contract.id)
        };
        let inputs: Vec<&InputSlot> = (main_inputs.iter().copied())
            .chain((candidate.positional_inputs()).filter(|input| !is_main(input)))
            .collect();
        let parameter_types: Vec<SlotType> = (self.inputs.iter())
            .map(InputSlotContract::slot_type)
            .collect();
        // Parameters of one type rank an input alike.
        let ranks = RefCell::new(HashMap::new());
        let matched = match_by_role_then_rank(
            &(self.inputs.iter())
                .map(|parameter| parameter.role.as_ref())
                .collect::<Vec<_>>(),
            &(inputs.iter())
                .map(|input| input.contract.role.as_ref())
                .collect::<Vec<_>>(),
            |parameter, input| {
                let slot_type = &parameter_types[parameter];
                if let Some(rank) = ranks.borrow().get(&(input, slot_type)) {
                    return *rank;
                }
                let rank = type_rank(candidate, &inputs[input].contract, slot_type);
                ranks.borrow_mut().insert((input, slot_type), rank);
                rank
            },
            &TypeRank::BEST_FIRST,
            Ties::InOrder,
            |parameter, input| Blocked::Mistyped {
                parameter_type: parameter_types[parameter].clone(),
                input: inputs[input].contract.id.clone(),
            },
        )?;
        (self.inputs.iter().zip(matched))
            .map(|(parameter, input)| {
                input
                    .map(|input| inputs[input])
                    .ok_or_else(|| Blocked::NoInputFor {
                        parameter_type: parameter.slot_type(),
                    })
            })
            .collect()
    }
}

/// How `input`, of `candidate`, takes a wire of `slot_type` ([`TypeRank`]): as it is, a subtype,
/// lifted - its code applying a function of it - or a single value converted as is (a Number into
/// a Percentage, `relabels_as_is`). `None` where it does not take it, a wire included.
fn type_rank(
    candidate: &Interface,
    input: &InputSlotContract,
    slot_type: &SlotType,
) -> Option<TypeRank> {
    if !input.takes_a_wire() {
        return None;
    }
    // Only a generic or dimension-following input is bound to what is wired into it; whether it
    // takes it depends on the types it binds alone, which no encoding changes.
    let bound_types = if input.is_generic() || input.follows_dimension() {
        let wired =
            |id: &SlotId| (*id == input.id).then(|| Arriving::encoding_unknown(slot_type.clone()));
        candidate.bind(None, wired).ok()?
    } else {
        BoundTypes::default()
    };
    let applied = input.applied(slot_type, bound_types.dimension()).is_some();
    // A generic input applying a function is bound to the function's type.
    let bound = if applied && input.is_generic() {
        slot_type.clone()
    } else {
        input.bound_type(&bound_types).ok()?
    };
    let takes = applied || slot_type.is_subtype_of(&bound);
    let (Some(own), Some(passed)) = (bound.as_leaf(), slot_type.as_leaf()) else {
        return takes.then_some(TypeRank::Same);
    };
    let rank = TypeRank::between(*own.value_type(), *passed.value_type());
    if takes {
        // A function applied by the domain rule gives values of no type its input relates to: a
        // shape called at a Rotate's point.
        return Some(rank.unwrap_or(TypeRank::Conversion));
    }
    let both_values = *own.form() == Form::Value && *passed.form() == Form::Value;
    rank.filter(|rank| both_values && *rank == TypeRank::Conversion)
}

impl Blocked {
    /// The user error refusing the scene, with what the user can do about it; a caller adds which
    /// scene and which reader.
    pub fn error(&self) -> Error {
        match self {
            Blocked::NoInputFor { parameter_type } => {
                user_error!("none of its inputs takes the {parameter_type} argument")
            }
            Blocked::Mistyped {
                parameter_type,
                input,
            } => user_error!(
                "its input '{input}' plays the role of the {parameter_type} argument, which it does not take"
            ),
            Blocked::Wired {
                parameter_type,
                input,
            } => user_error!(
                "something is wired into its input '{input}', which would take the {parameter_type} argument"
            )
            .fix(format!("unplug '{input}' to pass the scene itself"))
            .attach(UnplugSourceInput(input.clone())),
            Blocked::NotAnArgument {
                parameter_type,
                input,
                why,
            } => {
                let refused = |why: &str| {
                    user_error!(
                        "its input '{input}', which would take the {parameter_type} argument, {why}"
                    )
                };
                match why {
                    NotAnArgument::ReadAsData { by: Some(by) } => {
                        refused(&format!("is read as data by '{by}', computed once"))
                    }
                    NotAnArgument::ReadAsData { by: None } => {
                        refused("is read as data, computed once")
                    }
                    NotAnArgument::NotOneValue => refused("takes more than one value")
                        .fix("wire it into an input taking a single value"),
                    NotAnArgument::Unused => refused("is used by nothing it gives"),
                    NotAnArgument::NotYetSupportedByItsFormat => unsupported_error!(
                        "its input '{input}', which would take the {parameter_type} argument, cannot take an argument yet"
                    ),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
