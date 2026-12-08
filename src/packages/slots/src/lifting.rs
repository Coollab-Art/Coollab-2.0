//! A function wired where the code of a Brick reads one value, applied by type, as v1 composed:
//! lifted when what it computes fits the input (a noise into a Disk's radius, read at the Disk's
//! point), or - into an input playing an archetype part - called at the value the input would
//! hold when its parameter fits it (a Disk into a Rotate's point: the Disk read at the rotated
//! point), lifting first when both fit. And a Brick passed as a function of its role inputs where
//! a consumer reads a function of their types: a wire then reads that function in place of its
//! value ([`PassedAsFunction::function_read_by`]). See `307-ValueFunctions in the Compiler.md` and
//! `315-Lifting and the Domain Rule.md`.

use crate::{
    BoundTypes, Carrier, CodeEncoding, Dimension, Form, InputSlot, InputSlotContract, Interface,
    LeafType, OutputSlot, OutputSlotContract, Parameter, Parameters, Plug, PlugEnd, PlugTo,
    Refusal, Role, Side, SlotId, SlotType, plug,
};
use utils::{OptionExt, Result, ResultExt, user_error};

/// How the code of an input reads what is wired into it ([`crate::Offer::application`]).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Application {
    /// As it is: a value as a value, a function as a function, or a single value as a constant
    /// function.
    #[default]
    Direct,
    /// A function whose values fit the input, which reads it at the point its own UiNode is
    /// evaluated at: its parameters become the UiNode's.
    Lifted,
    /// A function whose parameter the values of an input playing an archetype part fit, called at
    /// the value the UiNode computes: the UiNode becomes that function, of what it computes at.
    ByDomainRule,
}

/// Whether an input plays an archetype's input part - a role input, which the domain rule applies
/// to and a Brick passed as a function takes as its arguments (an Outline's shape, a blend's over
/// and under) - or none.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum InputKind {
    Role,
    Ordinary,
}

/// An input whose code applies what is wired into it by type: lifted or by the domain rule.
#[derive(Clone, Debug)]
pub struct AppliedInput {
    pub id: SlotId,
    pub application: Application,
    /// The type of what is wired into it.
    pub wired: LeafType,
    /// The encoding of the function wired into it, where it applies it by the domain rule: the
    /// one its UiNode computes in (`BoundTypes::applied_encoding`). `None` where it lifts it, and
    /// where no placement has solved it yet.
    pub wired_encoding: Option<CodeEncoding>,
}

impl InputSlotContract {
    /// [`InputKind::Role`] where it plays the part of an archetype's input.
    pub fn input_kind(&self) -> InputKind {
        match &self.role {
            Some(Role::Archetype(part)) if part.side() == Side::Input => InputKind::Role,
            Some(_) | None => InputKind::Ordinary,
        }
    }

    /// How its code reads `wired`, wired into it whole, its scene bound to `dimension`:
    /// [`Application::Direct`] for an input of data, which no code calls.
    pub fn application_of(&self, wired: &SlotType, dimension: Dimension) -> Application {
        match (self.leaf_in(dimension), wired.as_leaf()) {
            (Some(leaf), Some(wired)) if leaf.carrier() == Carrier::Code => {
                application_of_types(&leaf.slot_type, self.input_kind(), wired)
            }
            _ => Application::Direct,
        }
    }

    /// What its code applies of `wired`, wired whole into it, its scene bound to `dimension`:
    /// `None` where it reads it as it is ([`Self::application_of`]).
    pub fn applied(&self, wired: &SlotType, dimension: Dimension) -> Option<AppliedInput> {
        match (self.application_of(wired, dimension), wired) {
            (
                application @ (Application::Lifted | Application::ByDomainRule),
                SlotType::Leaf(leaf),
            ) => Some(AppliedInput {
                id: self.id.clone(),
                application,
                wired: leaf.clone(),
                wired_encoding: None,
            }),
            _ => None,
        }
    }

    /// What its code applies of what a placement binding `bound_types` binds it to
    /// ([`Self::applied`]), with the encoding it solved for it.
    pub fn applied_at(&self, bound_types: &BoundTypes) -> Option<AppliedInput> {
        let applied = self.applied(bound_types.type_of(&self.id)?, bound_types.dimension())?;
        Some(AppliedInput {
            wired_encoding: bound_types.applied_encoding(&self.id),
            ..applied
        })
    }
}

/// How the code of an input declared `declared`, of `kind`, reads `wired`: [`plug`]'s answer
/// between the two.
pub fn application_of_types(declared: &LeafType, kind: InputKind, wired: &LeafType) -> Application {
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
            input_kind: kind,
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

/// The form of a UiNode evaluated at `own`, its own parameters (none for a single value), whose
/// inputs `lifted`, each an id and the form of what is lifted into it, read at its point: their
/// parameters merged with its own by ValueType, or the lifted ones' when it has none. A user error
/// naming both when two disagree.
pub fn merged_form(own: &Form, lifted: &[(&SlotId, &Form)]) -> Result<Form> {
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

/// The encoding code computing in `computed` gives its value in once its inputs are `applied`:
/// that of the function a domain input applies by the domain rule, which the UiNode becomes,
/// else `computed`. An internal error where no placement has solved that function's encoding
/// (`BoundTypes::applied_encoding`).
pub fn applied_code_encoding(
    computed: CodeEncoding,
    applied: &[AppliedInput],
) -> Result<CodeEncoding> {
    let Some(domain) =
        (applied.iter()).find(|input| input.application == Application::ByDomainRule)
    else {
        return Ok(computed);
    };
    domain.wired_encoding.with_internal_context(|| {
        format!(
            "the encoding of the function wired into `{}`, applied by the domain rule, is unknown",
            domain.id
        )
    })
}

/// The type an output declared `declared` gives once its inputs are `applied`: the function a
/// domain input is called as, of what the UiNode computes at; else `declared` over the parameters
/// merged with the lifted ones' ([`merged_form`]). A user error on two inputs read by the domain
/// rule, or one in a UiNode computing no single value of its parameter.
pub fn placed_output(declared: &LeafType, applied: &[AppliedInput]) -> Result<LeafType> {
    let mut by_domain_rule =
        (applied.iter()).filter(|input| input.application == Application::ByDomainRule);
    let lifted: Vec<(&SlotId, &Form)> = (applied.iter())
        .filter(|input| input.application == Application::Lifted)
        .map(|input| (&input.id, input.wired.form()))
        .collect();
    let (domain, another) = (by_domain_rule.next(), by_domain_rule.next());
    if let (Some(first), Some(second)) = (domain, another) {
        let (first, second) = (&first.id, &second.id);
        return Err(user_error!(
            "functions are wired into '{first}' and '{second}', each called at the value it would hold: only one may be"
        )
        .fix(format!("unplug '{first}' or '{second}'")));
    }
    let Some(AppliedInput {
        id: input,
        wired: function,
        ..
    }) = domain
    else {
        let form = merged_form(declared.form(), &lifted)?;
        return Ok(declared.clone().in_form(form));
    };
    let computes_its_parameter = fits_the_domain_of(declared, function);
    if !computes_its_parameter {
        return Err(user_error!(
            "'{input}' calls the function wired into it at what the UiNode computes, a {}, which it does not take",
            SlotType::Leaf(declared.clone())
        )
        .fix(format!("wire into '{input}' a function of a {}", declared.value_type().label())));
    }
    // Only its error matters: the UiNode becomes the function its domain input is called as.
    merged_form(function.form(), &lifted)?;
    Ok(function.clone())
}

fn have_the_same_value_types(first: &Form, second: &Form) -> bool {
    let sorted = |form: &Form| {
        let mut value_types: Vec<_> = (form.parameters().into_iter())
            .flat_map(Parameters::value_types)
            .collect();
        value_types.sort_by_key(|value_type| value_type.label());
        value_types
    };
    sorted(first) == sorted(second)
}

/// The parameters of `form`, for a user: a merged form is always a function.
fn parameters_label(form: &Form) -> String {
    match form.parameters() {
        Some(parameters) => parameters.to_string(),
        None => "no parameter".to_owned(),
    }
}

/// A Brick read as the function of its role inputs it computes ([`Interface::passed_as_function`]).
#[derive(Clone, PartialEq, Debug)]
pub struct PassedAsFunction {
    /// What the user knows the scene as, for the errors.
    pub scene_label: String,
    pub passability: Passability,
}

/// Whether a Brick can be passed as the function of its role inputs, and as which.
#[derive(Clone, PartialEq, Debug)]
pub enum Passability {
    /// As this function: its role inputs, in order, to its output.
    Passable(SlotType),
    Blocked(NotPassable),
}

/// Why a Brick cannot be passed as a function of its role inputs.
#[derive(Clone, PartialEq, Debug)]
pub enum NotPassable {
    /// A single value is wired into its role input `input`, which `function_type`, the function
    /// it would be passed as, would take as its argument.
    ValueWired {
        function_type: SlotType,
        input: SlotId,
    },
    /// This role input is a function: the function passing the Brick would take one, which WGSL
    /// cannot.
    FunctionInput(SlotId),
}

impl PassedAsFunction {
    /// The function a wire from the Brick into `reader` reads in place of its value: the function
    /// of its role inputs, where `reader`'s code takes a function it fits - its role inputs then
    /// the function's arguments, whatever they would place while unwired. `Ok(None)` where the
    /// wire reads its value; a refusal where `reader` takes a function the Brick cannot be passed
    /// as.
    pub fn function_read_by(
        &self,
        reader: &InputSlotContract,
    ) -> std::result::Result<Option<&SlotType>, Refusal> {
        // A reader following the dimension takes the function of either dimension: the wire
        // binds it to that of the function.
        let reads: Vec<&LeafType> = reader
            .leaves()
            .filter(|leaf| leaf.carrier() == Carrier::Code)
            .map(|leaf| &leaf.slot_type)
            .filter(|reads| matches!(reads.form(), Form::Function { .. }))
            .collect();
        if reads.is_empty() {
            return Ok(None);
        }
        let fits = |function_type: &SlotType| {
            (function_type.as_leaf()).is_some_and(|function| {
                (reads.iter()).any(|reads| function.form().fits_into(reads.form()))
            })
        };
        let refused = |reason: &NotPassable| Refusal::NotPassable {
            scene_label: self.scene_label.clone(),
            reason: reason.clone(),
        };
        match &self.passability {
            Passability::Passable(function_type) => {
                Ok(fits(function_type).then_some(function_type))
            }
            Passability::Blocked(reason @ NotPassable::ValueWired { function_type, .. }) => {
                if fits(function_type) {
                    Err(refused(reason))
                } else {
                    Ok(None)
                }
            }
            // A Brick whose role input is a function cannot be passed as any function.
            Passability::Blocked(reason @ NotPassable::FunctionInput(_)) => Err(refused(reason)),
        }
    }
}

impl Interface {
    /// It as the function of its inputs `arguments` its one output computes in `dimension`, their
    /// types in that order to what the output computes: its other inputs, and that output
    /// returning the function. An internal error on one of several outputs, one no code computes,
    /// or an argument it has no single-value input of.
    pub fn as_function_of(&self, arguments: &[SlotId], dimension: Dimension) -> Result<Interface> {
        let (output, function, encoding) = self.function_of(arguments, dimension)?;
        Ok(Interface {
            inputs: (self.inputs.iter())
                .filter(|input| !arguments.contains(&input.contract.id))
                .cloned()
                .collect(),
            outputs: vec![OutputSlot::new(OutputSlotContract::computed_by_code(
                output, function, encoding,
            ))],
        })
    }

    /// The function of its inputs `arguments` its one output computes in `dimension`
    /// ([`Self::as_function_of`]): that output's id, the function's type, and the encoding its
    /// code computes it in.
    fn function_of(
        &self,
        arguments: &[SlotId],
        dimension: Dimension,
    ) -> Result<(SlotId, LeafType, CodeEncoding)> {
        let [output] = self.outputs.as_slice() else {
            return Err(utils::internal_error!(
                "a scene of {} outputs passed as a function",
                self.outputs.len()
            ));
        };
        let Some(computed) = (output.contract.leaf_in(dimension))
            .filter(|leaf| leaf.carrier() == Carrier::Code && *leaf.slot_type.form() == Form::Value)
        else {
            return Err(utils::internal_error!(
                "a scene passed as a function its code computes, but computing none"
            ));
        };
        let encoding = (computed.code_encoding).internal_context("a code output of no encoding")?;
        let parameters = (arguments.iter())
            .map(|argument| {
                let leaf = (self.input(argument.as_str()))
                    .and_then(|input| input.contract.leaf_in(dimension))
                    .filter(|leaf| *leaf.slot_type.form() == Form::Value)
                    .with_internal_context(|| {
                        format!("a scene passed as a function of `{argument}`, no single value it takes")
                    })?;
                Ok(Parameter {
                    id: argument.to_string().into(),
                    value_type: *leaf.slot_type.value_type(),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let parameters = Parameters::new(parameters)
            .internal_context("the parameters of a scene passed as a function")?;
        let function = (computed.slot_type.clone()).in_form(Form::Function { parameters });
        Ok((output.contract.id.clone(), function, encoding))
    }

    /// The inputs whose code applies what `bound_types` binds them to ([`InputSlotContract::applied`]).
    pub fn applied_inputs(&self, bound_types: &BoundTypes) -> Vec<AppliedInput> {
        (self.positional_inputs())
            .filter_map(|input| input.contract.applied_at(bound_types))
            .collect()
    }

    /// Its inputs playing an archetype's input part, in order.
    pub fn role_inputs(&self) -> impl Iterator<Item = &InputSlot> {
        (self.inputs.iter()).filter(|input| input.contract.input_kind() == InputKind::Role)
    }

    /// It, the scene `scene_label`, as a function of its role inputs - their types to its one
    /// single value of code - where `wired` gives the type of what is wired into each of its
    /// inputs and its placement binds `dimension` (`Self::bound_dimension`). `None` for one with
    /// no role input, no such output, or a function wired into an input taking one value, which
    /// makes its output a function already.
    pub fn passed_as_function(
        &self,
        scene_label: &str,
        dimension: Dimension,
        wired: impl Fn(&SlotId) -> Option<SlotType>,
    ) -> Option<PassedAsFunction> {
        let [output] = self.outputs.as_slice() else {
            return None;
        };
        let output = output.contract.leaf_in(dimension)?;
        if output.carrier() != Carrier::Code || *output.slot_type.form() != Form::Value {
            return None;
        }
        let mut function_input = None;
        let mut value_wired = None;
        let mut parameters = Vec::new();
        for input in &self.inputs {
            let id = &input.contract.id;
            let plays_a_part = input.contract.input_kind() == InputKind::Role;
            // An input of no value - a Table its code reads the rows of - is no argument of the
            // function, nor anything a wire turns into one.
            let Some(leaf) = input.contract.leaf_in(dimension) else {
                if plays_a_part {
                    return None;
                }
                continue;
            };
            let wired = wired(id);
            let wires_a_function = (wired.as_ref().and_then(SlotType::as_leaf))
                .is_some_and(|wired| *wired.form() != Form::Value);
            // A function wired into a role input, or lifted into an ordinary one: what the Brick
            // computes is no function of its role inputs to pass.
            if wires_a_function && (plays_a_part || *leaf.slot_type.form() == Form::Value) {
                return None;
            }
            if !plays_a_part {
                continue;
            }
            if wired.is_some() {
                value_wired.get_or_insert_with(|| id.clone());
            }
            if *leaf.slot_type.form() != Form::Value {
                function_input.get_or_insert_with(|| id.clone());
                continue;
            }
            parameters.push(Parameter {
                id: id.to_string().into(),
                value_type: *leaf.slot_type.value_type(),
            });
        }
        let passability = match function_input {
            Some(input) => Passability::Blocked(NotPassable::FunctionInput(input)),
            None if parameters.is_empty() => return None,
            None => {
                let parameters = Parameters::new(parameters).ok()?;
                let function_type = SlotType::Leaf(
                    (output.slot_type.clone()).in_form(Form::Function { parameters }),
                );
                match value_wired {
                    Some(input) => Passability::Blocked(NotPassable::ValueWired {
                        function_type,
                        input,
                    }),
                    None => Passability::Passable(function_type),
                }
            }
        };
        Some(PassedAsFunction {
            scene_label: scene_label.to_owned(),
            passability,
        })
    }
}

#[cfg(test)]
mod tests;
