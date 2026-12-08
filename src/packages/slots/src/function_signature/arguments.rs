//! Which inputs of a scene passed as a function take the parameters its reader calls it with:
//! the one rule every function input matches by, whatever the scene's format. The scene's other
//! inputs keep what they are wired or set to.

use crate::{
    Arriving, Carrier, Form, InputSlot, InputSlotContract, Interface, Signature, SlotId, SlotType,
    reads_as_is,
};
use utils::{Error, user_error};

/// Whether a scene can be passed as the function a reader's signature calls
/// ([`Interface::passed_as`]).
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
}

/// Why an input cannot take the argument of a function its scene is passed as
/// ([`InputSlot::can_be_argument`]).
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

/// How far [`matched_inputs`] looks for the input of a parameter.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Matching {
    /// By the role the parameter plays, then by its name: a row's columns, which a scene called on
    /// each row reads by name.
    ByRoleAndName,
    /// Then by its type: the scene's main input taking it, else its first positional one.
    AlsoByType,
}

impl Interface {
    /// It as the function `signature` calls, a wire from it into its reader's input deciding
    /// ([`Signature::arguments_in`]); blocked where an argument goes into an input
    /// `is_users_wire` says the user wired - a pick or a default is no wire of the user's - or one
    /// that cannot be an argument ([`InputSlotContract::can_be_argument`]).
    pub fn passed_as(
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
            if let Some(Err(why)) = (self.input(input.as_str())).map(InputSlot::can_be_argument) {
                return PassedAs::Blocked(Blocked::NotAnArgument {
                    parameter,
                    input,
                    why,
                });
            }
        }
        PassedAs::Passable { arguments }
    }
}

impl InputSlot {
    /// Whether it can take the argument of a function its scene is passed as: as its scene's
    /// format decided ([`InputSlot::as_argument`]), else as its contract says
    /// ([`InputSlotContract::can_be_argument`]).
    pub fn can_be_argument(&self) -> Result<(), NotAnArgument> {
        match &self.as_argument {
            Some(decided) => decided.clone(),
            None => self.contract.can_be_argument(),
        }
    }
}

impl InputSlotContract {
    /// Whether it can take the argument of a function its scene is passed as: an input of one
    /// value its scene's code reads, which a reader's code then passes per point.
    pub fn can_be_argument(&self) -> Result<(), NotAnArgument> {
        let mut leaves = self.leaves().peekable();
        if leaves.peek().is_none() {
            return Err(NotAnArgument::NotOneValue);
        }
        for leaf in leaves {
            if *leaf.slot_type.form() != Form::Value {
                return Err(NotAnArgument::NotOneValue);
            }
            if leaf.carrier() != Carrier::Code {
                return Err(NotAnArgument::ReadAsData { by: None });
            }
        }
        Ok(())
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
        let matched = matched_inputs(&self.inputs, candidate, Matching::AlsoByType)?;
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

/// The input of `candidate` taking each of `parameters`, in their order, as `matching` looks for
/// it ([`Signature::arguments_in`]); `None` for a parameter none takes. Blocked where an input
/// playing a parameter's role or of its name does not take its type.
pub(crate) fn matched_inputs<'a>(
    parameters: &[InputSlotContract],
    candidate: &'a Interface,
    matching: Matching,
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
    if matching == Matching::ByRoleAndName {
        return Ok(matched);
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
    /// It for the user, as the error refusing the scene.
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
            .fix(format!("unplug '{input}'")),
            Blocked::NotAnArgument {
                parameter,
                input,
                why,
            } => {
                let why = match why {
                    NotAnArgument::ReadAsData { by: Some(by) } => {
                        format!("is read as data by '{by}', computed once")
                    }
                    NotAnArgument::ReadAsData { by: None } => {
                        "is read as data, computed once".to_owned()
                    }
                    NotAnArgument::NotOneValue => "takes more than one value".to_owned(),
                    NotAnArgument::Unused => "is used by nothing it gives".to_owned(),
                };
                user_error!("its input '{input}', which would take '{parameter}', {why}")
            }
        }
    }
}
