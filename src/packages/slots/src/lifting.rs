//! A function wired where the code of a Brick reads one value, applied by type, as v1 composed:
//! lifted when what it computes fits the input (a noise into a Disk's radius, read at the Disk's
//! point), or - into an input playing an archetype part - called at the value the input would
//! hold when its parameter fits it (a Disk into a Rotate's point: the Disk read at the rotated
//! point), lifting first when both fit. And a Brick passed as a function of its role inputs where
//! a consumer reads a function of their types. See `307-ValueFunctions in the Compiler.md` and
//! `315-Lifting and the Domain Rule.md`.

use crate::{
    Carrier, Form, InputSlot, InputSlotContract, Interface, LeafType, Parameter, Parameters, Plug,
    PlugEnd, PlugTo, Role, Side, SlotId, SlotType, ValueType, plug,
};
use utils::{Result, user_error};

/// How the code of an input reads what is wired into it ([`crate::Offer::application`]).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Application {
    /// As it is: a value as a value, a function as a function, or a single value as a constant
    /// function.
    #[default]
    Direct,
    /// A function whose values fit the input, which reads it at the point its own node is
    /// evaluated at: its parameters become the node's.
    Lifted,
    /// A function whose parameter the values of an input playing an archetype part fit, called at
    /// the value the node computes: the node becomes that function, of what it computes at.
    Domain,
    /// A Brick whose role inputs nothing is wired into, passed as the function of them it
    /// computes.
    AsFunction,
}

impl InputSlotContract {
    /// Whether it plays the part of an archetype's input: what a role input is (an Outline's
    /// shape, a blend's over and under).
    pub fn plays_an_input_part(&self) -> bool {
        matches!(&self.role, Some(Role::Archetype(part)) if part.side() == Side::Input)
    }

    /// How its code reads `wired`, wired into it whole: [`Application::Direct`] for an input of
    /// data, which no code calls.
    pub fn application_of(&self, wired: &SlotType) -> Application {
        match (self.leaf(), wired.as_leaf()) {
            (Some(leaf), Some(wired)) if leaf.carrier == Carrier::Code => {
                application_of_types(&leaf.slot_type, self.plays_an_input_part(), wired)
            }
            _ => Application::Direct,
        }
    }
}

/// How the code of an input declared `declared` - `plays_an_input_part` when a role input - reads
/// `wired`: [`plug`]'s answer between the two.
pub fn application_of_types(
    declared: &LeafType,
    plays_an_input_part: bool,
    wired: &LeafType,
) -> Application {
    let (from, to) = (
        SlotType::Leaf(wired.clone()),
        SlotType::Leaf(declared.clone()),
    );
    let read_by_code = |slot_type| PlugEnd {
        carrier: Carrier::Code,
        ..PlugEnd::new(slot_type)
    };
    let plugged = plug(
        read_by_code(&from),
        PlugTo {
            end: read_by_code(&to),
            plays_an_input_part,
            ..PlugTo::new(&to)
        },
    );
    match plugged {
        Plug::Allowed(offer) => offer.application(),
        Plug::Refused(_) => Application::Direct,
    }
}

/// The type a function is lifted into an input of `declared`, its own value type, at: the input
/// in the function's form. `None` when `wired` is no function, or `declared` no single value.
pub(crate) fn lifted_type(declared: &LeafType, wired: &LeafType) -> Option<LeafType> {
    match (declared.form(), wired.form()) {
        (Form::Value, Form::Function { .. }) => {
            Some(declared.clone().in_form(wired.form().clone()))
        }
        _ => None,
    }
}

/// Whether the values of an input of `declared` fit the one parameter of `wired`, a function
/// called at them by the domain rule.
pub(crate) fn fits_the_domain_of(declared: &LeafType, wired: &LeafType) -> bool {
    let Form::Function { parameters } = wired.form() else {
        return false;
    };
    match (declared.form(), parameters.as_slice()) {
        (Form::Value, [parameter]) => declared.value_type().is_subtype_of(&parameter.value_type),
        _ => false,
    }
}

/// The form of a node evaluated at `own`, its own parameters (none for a single value), whose
/// inputs `lifted`, each an id and the form of what is lifted into it, read at its point: their
/// parameters merged with its own by ValueType, or the lifted ones' when it has none. A user error
/// naming both when two disagree.
pub fn merged_parameters(own: &Form, lifted: &[(&SlotId, &Form)]) -> Result<Form> {
    let mut merged: Option<(Option<&SlotId>, &Form)> = match own {
        Form::Function { .. } => Some((None, own)),
        Form::Value | Form::List => None,
    };
    for &(input, form) in lifted {
        let Some((first, merged_form)) = merged else {
            merged = Some((Some(input), form));
            continue;
        };
        if !have_the_same_value_types(merged_form, form) {
            let first = match first {
                Some(first) => {
                    format!("'{first}', a function of {}", parameters_label(merged_form))
                }
                None => format!("its own point, of {}", parameters_label(merged_form)),
            };
            return Err(user_error!(
                "'{input}' reads a function of {}, which does not merge with {first}",
                parameters_label(form)
            )
            .fix("wire functions of the same parameters"));
        }
    }
    Ok(merged.map_or(Form::Value, |(_, form)| form.clone()))
}

/// The type an output declared `declared` gives once its inputs are `applied` - each its id, how
/// it is read and the type of what is wired into it: the function a domain input is called as, of
/// what the node computes at; else `declared` over the parameters merged with the lifted ones'
/// ([`merged_parameters`]). A user error on two inputs read by the domain rule, or one in a node
/// computing no single value of its parameter.
pub fn placed_output(
    declared: &LeafType,
    applied: &[(&SlotId, Application, &LeafType)],
) -> Result<LeafType> {
    let mut domains = applied
        .iter()
        .filter(|(_, application, _)| *application == Application::Domain);
    let lifted: Vec<(&SlotId, &Form)> = (applied.iter())
        .filter(|(_, application, _)| *application == Application::Lifted)
        .map(|(id, _, wired)| (*id, wired.form()))
        .collect();
    let (domain, another) = (domains.next(), domains.next());
    if let (Some((first, ..)), Some((second, ..))) = (domain, another) {
        return Err(user_error!(
            "functions are wired into '{first}' and '{second}', each called at the value it would hold: only one may be"
        )
        .fix(format!("unplug '{first}' or '{second}'")));
    }
    let Some((input, _, function)) = domain else {
        let form = merged_parameters(declared.form(), &lifted)?;
        return Ok(declared.clone().in_form(form));
    };
    let computes_its_parameter = fits_the_domain_of(declared, function);
    if !computes_its_parameter {
        return Err(user_error!(
            "'{input}' calls the function wired into it at what the node computes, a {}, which it does not take",
            SlotType::Leaf(declared.clone())
        )
        .fix(format!("wire into '{input}' a function of a {}", declared.value_type().label())));
    }
    merged_parameters(function.form(), &lifted)?;
    Ok((*function).clone())
}

fn have_the_same_value_types(first: &Form, second: &Form) -> bool {
    let (mut first, mut second) = (value_types_of(first), value_types_of(second));
    first.sort_by_key(|value_type| value_type.label());
    second.sort_by_key(|value_type| value_type.label());
    first == second
}

fn value_types_of(form: &Form) -> Vec<ValueType> {
    match form {
        Form::Function { parameters } => (parameters.as_slice().iter())
            .map(|parameter| parameter.value_type)
            .collect(),
        Form::Value | Form::List => Vec::new(),
    }
}

fn parameters_label(form: &Form) -> String {
    let labels: Vec<&str> = (value_types_of(form).iter())
        .map(ValueType::label)
        .collect();
    format!("({})", labels.join(", "))
}

/// A Brick read as the function of its role inputs it computes ([`Interface::passed_as_function`]).
#[derive(Clone, PartialEq, Debug)]
pub struct PassedAsFunction {
    /// What the user knows the scene as, for the errors.
    pub scene: String,
    /// Its role inputs, in order, to its output; `None` where one is a function itself.
    pub function_type: Option<SlotType>,
    /// Why it cannot be passed, if it cannot.
    pub blocked: Option<NotPassable>,
}

/// Why a Brick cannot be passed as a function of its role inputs.
#[derive(Clone, PartialEq, Debug)]
pub enum NotPassable {
    /// A single value is wired into this role input, which a function would take as its argument.
    ValueWired(SlotId),
    /// This role input is a function: the function passing the Brick would take one, which WGSL
    /// cannot.
    FunctionInput(SlotId),
}

impl Interface {
    /// Its inputs playing an archetype's input part, in order.
    pub fn role_inputs(&self) -> impl Iterator<Item = &InputSlot> {
        (self.inputs.iter()).filter(|input| input.contract.plays_an_input_part())
    }

    /// It, the scene `scene`, as a function of its role inputs - their types to its one single
    /// value of code - where `wired` gives the type of what is wired into each of its inputs.
    /// `None` for one with no role input, no such output, or a function wired into a role input,
    /// which makes its output a function already.
    pub fn passed_as_function(
        &self,
        scene: &str,
        wired: impl Fn(&SlotId) -> Option<SlotType>,
    ) -> Option<PassedAsFunction> {
        let [output] = self.outputs.as_slice() else {
            return None;
        };
        let output = output.contract.leaf()?;
        if output.carrier != Carrier::Code || *output.slot_type.form() != Form::Value {
            return None;
        }
        let mut parameters = Vec::new();
        let mut blocked = None;
        for input in self.role_inputs() {
            let id = &input.contract.id;
            let leaf = input.contract.leaf()?;
            match wired(id) {
                Some(wired)
                    if wired
                        .as_leaf()
                        .is_some_and(|wired| *wired.form() != Form::Value) =>
                {
                    return None;
                }
                Some(_) => {
                    blocked.get_or_insert(NotPassable::ValueWired(id.clone()));
                }
                None => {}
            }
            if *leaf.slot_type.form() != Form::Value {
                blocked.get_or_insert(NotPassable::FunctionInput(id.clone()));
                continue;
            }
            parameters.push(Parameter {
                id: id.to_string().into(),
                value_type: *leaf.slot_type.value_type(),
            });
        }
        if parameters.is_empty() && blocked.is_none() {
            return None;
        }
        let function_type = match blocked {
            Some(NotPassable::FunctionInput(_)) => None,
            Some(NotPassable::ValueWired(_)) | None => {
                let parameters = Parameters::new(parameters).ok()?;
                Some(SlotType::Leaf(
                    output
                        .slot_type
                        .clone()
                        .in_form(Form::Function { parameters }),
                ))
            }
        };
        Some(PassedAsFunction {
            scene: scene.to_owned(),
            function_type,
            blocked,
        })
    }
}

#[cfg(test)]
mod tests;
