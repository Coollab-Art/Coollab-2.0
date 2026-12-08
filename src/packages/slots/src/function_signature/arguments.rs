//! Which inputs of a scene passed as a function take the parameters its reader calls it with:
//! the one rule every function input matches by, whatever the scene's format. The scene's other
//! inputs keep what they are wired or set to.

use crate::{
    Arriving, Carrier, Form, InputSlot, InputSlotContract, Interface, Signature, SlotId, SlotType,
    UnplugSourceInput, reads_as_is,
};
use utils::{Error, unsupported_error, user_error};

/// Whether a scene can be passed as the function a reader's signature calls
/// ([`Interface::arguments_for`]).
#[derive(Clone, PartialEq, Debug)]
pub enum PassedAs {
    /// Its input taking each parameter, with the parameter's type, in the signature's order.
    Passable {
        arguments: Vec<(SlotId, SlotType)>,
    },
    Blocked(Blocked),
}

/// Why a scene cannot be passed as the function a reader's signature calls.
#[derive(Clone, PartialEq, Debug)]
pub enum Blocked {
    /// None of its inputs takes `parameter`, of `slot_type`.
    NoInputFor {
        parameter: SlotId,
        slot_type: SlotType,
    },
    /// Its input `input` stands for `parameter` - it plays the parameter's role, or has its
    /// name - but does not take its `slot_type`.
    Mistyped {
        parameter: SlotId,
        input: SlotId,
        slot_type: SlotType,
    },
    /// The user wired into `input`, which would take `parameter` as its argument.
    Wired { parameter: SlotId, input: SlotId },
    /// `input`, which would take `parameter`, cannot be an argument.
    NotAnArgument {
        parameter: SlotId,
        input: SlotId,
        why: NotAnArgument,
    },
    /// `input`, which would take `parameter`, can only be its scene's sole argument
    /// ([`ArgumentUse::SoleArgument`]), but `other` would take another.
    NotSoleArgument {
        parameter: SlotId,
        input: SlotId,
        other: SlotId,
    },
}

/// Whether an input can take the argument of a function its scene is passed as
/// ([`InputSlot::argument_use`]).
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ArgumentUse {
    Argument,
    /// An argument where no other input of its scene takes one: its scene's code merges the
    /// functions of two arguments into one - a graph scene, whose UiNodes lift the identity of
    /// each and merge their parameters by ValueType ([`crate::merged_form`]).
    // TODO(Functions) a graph passed as a function of several arguments, each read apart.
    SoleArgument,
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
}

impl Interface {
    /// The inputs taking the arguments of `signature`, as [`Signature::arguments_in`] picks them,
    /// unless one of them is an input `is_users_wire` says the user wired - a pick or a default
    /// is no wire of the user's - or one that cannot be an argument ([`InputSlot::argument_use`]).
    pub fn arguments_for(
        &self,
        signature: &Signature,
        is_users_wire: impl Fn(&SlotId) -> bool,
    ) -> PassedAs {
        let arguments = match signature.arguments_in(self) {
            Ok(arguments) => arguments,
            Err(blocked) => return PassedAs::Blocked(blocked),
        };
        for ((input, _), parameter) in arguments.iter().zip(&signature.inputs) {
            let (parameter, input) = (parameter.id.clone(), input.clone());
            if is_users_wire(&input) {
                return PassedAs::Blocked(Blocked::Wired { parameter, input });
            }
            let argument_use = (self.input(input.as_str())).map(|input| &input.argument_use);
            match argument_use {
                Some(ArgumentUse::Refused(why)) => {
                    return PassedAs::Blocked(Blocked::NotAnArgument {
                        parameter,
                        input,
                        why: why.clone(),
                    });
                }
                Some(ArgumentUse::SoleArgument) => {
                    if let Some((other, _)) = arguments.iter().find(|(other, _)| *other != input) {
                        return PassedAs::Blocked(Blocked::NotSoleArgument {
                            parameter,
                            input,
                            other: other.clone(),
                        });
                    }
                }
                Some(ArgumentUse::Argument) | None => {}
            }
        }
        PassedAs::Passable { arguments }
    }
}

impl InputSlotContract {
    /// Whether it can take the argument of a function its scene is passed as: an input of one
    /// value its scene's code reads, which a reader's code then passes per point.
    pub fn argument_use(&self) -> ArgumentUse {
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
    /// The input of `candidate` each of its parameters is passed into, with the parameter's type,
    /// in its order. Per parameter: the input playing its role; else the one of its name; else the
    /// candidate's main input - one playing an archetype's input part, a Sine's `x` - taking its
    /// type; else its first positional input left taking it. Each step claims inputs for every
    /// parameter before the next: a name is never lost to an earlier parameter's type. An input
    /// takes a type as it is, a subtype or lifted, never converted.
    pub fn arguments_in(&self, candidate: &Interface) -> Result<Vec<(SlotId, SlotType)>, Blocked> {
        let matched = matched_inputs(&self.inputs, candidate)?;
        (self.inputs.iter().zip(matched))
            .map(|(parameter, input)| {
                let slot_type = parameter.slot_type();
                match input {
                    Some(input) => Ok((input.contract.id.clone(), slot_type)),
                    None => Err(Blocked::NoInputFor {
                        parameter: parameter.id.clone(),
                        slot_type,
                    }),
                }
            })
            .collect()
    }
}

/// The input of `candidate` taking each of `parameters`, in their order
/// ([`Signature::arguments_in`]); `None` for a parameter none takes. Blocked where an input
/// playing a parameter's role or of its name does not take its type.
fn matched_inputs<'a>(
    parameters: &[InputSlotContract],
    candidate: &'a Interface,
) -> Result<Vec<Option<&'a InputSlot>>, Blocked> {
    let mut matched: Vec<Option<&InputSlot>> = vec![None; parameters.len()];
    let is_taken = |matched: &[Option<&InputSlot>], input: &InputSlot| {
        (matched.iter().flatten()).any(|taken| taken.contract.id == input.contract.id)
    };
    // By role, then by name: an input standing for a parameter claims it, or blocks.
    let stands_for: [&dyn Fn(&InputSlotContract, &InputSlot) -> bool; 2] = [
        &|parameter, input| {
            (parameter.role.as_ref()).is_some_and(|role| input.contract.role.as_ref() == Some(role))
        },
        &|parameter, input| input.contract.id == parameter.id,
    ];
    for stands_for in stands_for {
        for (index, parameter) in parameters.iter().enumerate() {
            if matched[index].is_some() {
                continue;
            }
            let found = (candidate.positional_inputs())
                .find(|input| !is_taken(&matched, input) && stands_for(parameter, input));
            let Some(input) = found else {
                continue;
            };
            let slot_type = parameter.slot_type();
            if !takes(candidate, &input.contract, &slot_type) {
                return Err(Blocked::Mistyped {
                    parameter: parameter.id.clone(),
                    input: input.contract.id.clone(),
                    slot_type,
                });
            }
            matched[index] = Some(input);
        }
    }
    // Then by type: the main inputs first - those playing its archetype's input parts; with no
    // archetype, none - then every positional one.
    let main_inputs = match candidate.archetype() {
        Some(_) => candidate.main_inputs(),
        None => Vec::new(),
    };
    for inputs in [main_inputs, candidate.positional_inputs().collect()] {
        for (index, parameter) in parameters.iter().enumerate() {
            if matched[index].is_some() {
                continue;
            }
            let slot_type = parameter.slot_type();
            matched[index] = (inputs.iter().copied()).find(|input| {
                !is_taken(&matched, input) && takes(candidate, &input.contract, &slot_type)
            });
        }
    }
    Ok(matched)
}

/// `input`, of `candidate`, takes a wire of `slot_type` as it is, a subtype, lifted - its code
/// applying a function of it - or a percentage its Number reads as is (a Keyframes called at an
/// age, [`reads_as_is`]).
fn takes(candidate: &Interface, input: &InputSlotContract, slot_type: &SlotType) -> bool {
    // Whether it takes it depends on the types it binds alone, which no encoding changes.
    let placed = candidate.placement(None, |id| {
        (*id == input.id).then(|| Arriving {
            slot_type: slot_type.clone(),
            encoding: None,
        })
    });
    let Ok(placed) = placed else {
        return false;
    };
    let dimension = placed.bound_types.dimension();
    let read_as_is = match (input.leaf_in(dimension), slot_type.as_leaf()) {
        (Some(own), Some(passed)) => {
            *own.slot_type.form() == Form::Value
                && *passed.form() == Form::Value
                && reads_as_is(*own.slot_type.value_type(), *passed.value_type())
        }
        _ => false,
    };
    read_as_is
        || input.applied(slot_type, dimension).is_some()
        || (input.bound_type(&placed.bound_types))
            .is_ok_and(|bound| slot_type.is_subtype_of(&bound))
}

impl Blocked {
    /// The user error refusing the scene, with what the user can do about it; a caller adds which
    /// scene and which reader.
    pub fn error(&self) -> Error {
        match self {
            Blocked::NoInputFor {
                parameter,
                slot_type,
            } => user_error!("it takes no '{parameter}', a {slot_type}"),
            Blocked::Mistyped {
                parameter,
                input,
                slot_type,
            } => user_error!(
                "its input '{input}' stands for '{parameter}', a {slot_type}, which it does not take"
            ),
            Blocked::Wired { parameter, input } => user_error!(
                "something is wired into its input '{input}', which would take '{parameter}'"
            )
            .fix(format!("unplug '{input}' to pass the scene itself"))
            .attach(UnplugSourceInput(input.clone())),
            Blocked::NotAnArgument {
                parameter,
                input,
                why,
            } => {
                let refused = |why: &str| {
                    user_error!("its input '{input}', which would take '{parameter}', {why}")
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
                }
            }
            Blocked::NotSoleArgument {
                parameter,
                input,
                other,
            } => unsupported_error!(
                "passing it as a function of both '{other}' and '{input}', which would take '{parameter}': it merges them into one"
            ),
        }
    }
}
