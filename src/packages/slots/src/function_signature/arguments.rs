//! Which inputs of a scene passed as a function take the parameters its reader calls it with:
//! the one rule every function input matches by, whatever the scene's format. The scene's other
//! inputs keep what they are wired or set to.

use crate::{
    Arriving, Carrier, Form, InputSlot, InputSlotContract, Interface, Signature, SlotId, SlotType,
    SubtypeReading, UnplugSourceInput, UsersWires, ValueType, reads_as_is,
};
use utils::{Error, unsupported_error, user_error};

/// Why a scene cannot be passed as the function a reader's signature calls.
#[derive(Clone, PartialEq, Debug)]
pub enum Blocked {
    /// None of its inputs takes `parameter`, of `slot_type`.
    NoInputFor {
        parameter: SlotId,
        slot_type: SlotType,
    },
    /// Its input `input` plays the role of `parameter` but does not take its `slot_type`.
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
    /// each and merge their parameters by ValueType ([`crate::merged_form`],
    /// `337-Arguments Chosen by the Reader.md`).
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
    /// The inputs taking the arguments of `signature`, in its order, as
    /// [`Signature::arguments_in`] picks them; blocked where one of them is an input the user
    /// wired, in `users_wires`, or one that cannot be an argument ([`InputSlot::argument_use`]).
    pub fn arguments_for(
        &self,
        signature: &Signature,
        users_wires: &UsersWires,
    ) -> Result<Vec<&InputSlot>, Blocked> {
        let arguments = signature.arguments_in(self)?;
        for (input, parameter) in arguments.iter().zip(&signature.inputs) {
            let (parameter, id) = (parameter.id.clone(), input.contract.id.clone());
            if users_wires.contains(&id) {
                return Err(Blocked::Wired {
                    parameter,
                    input: id,
                });
            }
            match input.argument_use() {
                ArgumentUse::Refused(why) => {
                    return Err(Blocked::NotAnArgument {
                        parameter,
                        input: id,
                        why,
                    });
                }
                ArgumentUse::SoleArgument => {
                    if let Some(other) = arguments.iter().find(|other| other.contract.id != id) {
                        return Err(Blocked::NotSoleArgument {
                            parameter,
                            input: id,
                            other: other.contract.id.clone(),
                        });
                    }
                }
                ArgumentUse::Argument => {}
            }
        }
        Ok(arguments)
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
    /// The input of `candidate` each of its parameters is passed into, in its order. Per
    /// parameter: the input playing its role, whatever its type's rank; else the input taking its
    /// type at the best [`TypeRank`], the candidate's main inputs - those playing an archetype's
    /// input part, a Sine's `x` - first among equals. Each rank claims inputs for every parameter
    /// before the next. Never by name: a name is the user's, arbitrary, translated, renamed. See
    /// `337-Arguments Chosen by the Reader.md`.
    pub fn arguments_in<'a>(
        &self,
        candidate: &'a Interface,
    ) -> Result<Vec<&'a InputSlot>, Blocked> {
        let matched = matched_inputs(&self.inputs, candidate)?;
        (self.inputs.iter().zip(matched))
            .map(|(parameter, input)| {
                input.ok_or_else(|| Blocked::NoInputFor {
                    parameter: parameter.id.clone(),
                    slot_type: parameter.slot_type(),
                })
            })
            .collect()
    }
}

/// How an input takes the type of a parameter passed into it, best first: what matching an
/// unroled parameter ranks its candidates by ([`Signature::arguments_in`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TypeRank {
    /// Of its ValueType.
    Same,
    /// A subtype kept as it is: an `Integer` into a `Number`.
    Subtype,
    /// Converted: a `Number` into a `Percentage`, read as is ([`reads_as_is`]).
    // TODO(Functions) any conversion a wire offers (a colour's luminance into a Number), once a
    // function's parameters are converted where it is called.
    Conversion,
    /// A subtype changing what the value means: a `Number` read as a grey `Color`, an `Opacity` as
    /// white.
    MeaningChanged,
}

impl TypeRank {
    const BEST_FIRST: [TypeRank; 4] = [
        TypeRank::Same,
        TypeRank::Subtype,
        TypeRank::Conversion,
        TypeRank::MeaningChanged,
    ];

    /// How an input of `own` takes a value of `passed`; `None` where it takes none.
    fn between(own: ValueType, passed: ValueType) -> Option<TypeRank> {
        if own == passed {
            return Some(TypeRank::Same);
        }
        match passed.subtype_reading(own) {
            Some(SubtypeReading::Kept) => Some(TypeRank::Subtype),
            Some(SubtypeReading::Grey | SubtypeReading::WhiteAtAlpha) => {
                Some(TypeRank::MeaningChanged)
            }
            None => reads_as_is(own, passed).then_some(TypeRank::Conversion),
        }
    }
}

/// The input of `candidate` taking each of `parameters`, in their order
/// ([`Signature::arguments_in`]); `None` for a parameter none takes. Blocked where an input
/// playing a parameter's role does not take its type.
fn matched_inputs<'a>(
    parameters: &[InputSlotContract],
    candidate: &'a Interface,
) -> Result<Vec<Option<&'a InputSlot>>, Blocked> {
    // The main inputs first - those playing its archetype's input parts; with no archetype,
    // none - then every other positional one: the order ties within a rank are broken in.
    let main_inputs = match candidate.archetype() {
        Some(_) => candidate.main_inputs(),
        None => Vec::new(),
    };
    let is_main =
        |input: &InputSlot| (main_inputs.iter()).any(|main| main.contract.id == input.contract.id);
    let inputs: Vec<&InputSlot> = (main_inputs.iter().copied())
        .chain((candidate.positional_inputs()).filter(|input| !is_main(input)))
        .collect();
    // `ranks[parameter][input]`: each a placement, computed once.
    let ranks: Vec<Vec<Option<TypeRank>>> = (parameters.iter())
        .map(|parameter| {
            let slot_type = parameter.slot_type();
            (inputs.iter())
                .map(|input| type_rank(candidate, &input.contract, &slot_type))
                .collect()
        })
        .collect();
    let mut matched: Vec<Option<usize>> = vec![None; parameters.len()];
    // By role: an input playing a parameter's role claims it, or blocks.
    for (index, parameter) in parameters.iter().enumerate() {
        let Some(role) = &parameter.role else {
            continue;
        };
        let found = (0..inputs.len()).find(|&at| {
            !matched.contains(&Some(at)) && inputs[at].contract.role.as_ref() == Some(role)
        });
        let Some(at) = found else {
            continue;
        };
        if ranks[index][at].is_none() {
            return Err(Blocked::Mistyped {
                parameter: parameter.id.clone(),
                input: inputs[at].contract.id.clone(),
                slot_type: parameter.slot_type(),
            });
        }
        matched[index] = Some(at);
    }
    // Then by rank, best first.
    for rank in TypeRank::BEST_FIRST {
        for index in 0..parameters.len() {
            if matched[index].is_none() {
                matched[index] = (0..inputs.len())
                    .find(|&at| !matched.contains(&Some(at)) && ranks[index][at] == Some(rank));
            }
        }
    }
    Ok((matched.into_iter())
        .map(|at| at.map(|at| inputs[at]))
        .collect())
}

/// How `input`, of `candidate`, takes a wire of `slot_type` ([`TypeRank`]): as it is, a subtype,
/// lifted - its code applying a function of it - or a single value converted as is (a Number into
/// a Percentage, [`reads_as_is`]). `None` where it does not take it.
fn type_rank(
    candidate: &Interface,
    input: &InputSlotContract,
    slot_type: &SlotType,
) -> Option<TypeRank> {
    // Whether it takes it depends on the types it binds alone, which no encoding changes.
    let placed = candidate.placement(None, |id| {
        (*id == input.id).then(|| Arriving {
            slot_type: slot_type.clone(),
            encoding: None,
        })
    });
    let placed = placed.ok()?;
    let bound = input.bound_type(&placed.bound_types).ok()?;
    let takes = input
        .applied(slot_type, placed.bound_types.dimension())
        .is_some()
        || slot_type.is_subtype_of(&bound);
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
            Blocked::NoInputFor {
                parameter,
                slot_type,
            } => user_error!("it takes no '{parameter}', a {slot_type}"),
            Blocked::Mistyped {
                parameter,
                input,
                slot_type,
            } => user_error!(
                "its input '{input}' plays the role of '{parameter}', a {slot_type}, which it does not take"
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
