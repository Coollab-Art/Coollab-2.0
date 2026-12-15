//! A function wired where the code of a Brick reads one value, applied by type, as v1 composed:
//! lifted when what it computes fits the input (a noise into a Disk's radius, read at the Disk's
//! point), or - into an input playing an archetype part - called at the value the input would
//! hold when its parameter fits it (a Disk into a Rotate's point: the Disk read at the rotated
//! point), lifting first when both fit. A function of the point wired where the code reads a
//! function of no position it does not fit is lifted too, read at the point whatever arguments
//! the code passes (an image into a `Number -> Color`, [`Form::lifts_into_function`]). And a scene
//! computing a single value passed as a function of some of its inputs where a consumer reads a
//! function: a wire then reads that function in place of its value
//! ([`Interface::read_as_function_by`]). See `307-ValueFunctions in the Compiler.md`,
//! `315-Lifting and the Domain Rule.md` and `347-Lifting into Function Inputs.md`.

use crate::{
    AcceptedEncodings, AlphaEncoding, Blocked, BoundTypes, Carrier, CodeEncoding, Dimension, Form,
    InputSlotContract, Interface, LeafType, OutputSlot, OutputSlotContract, Parameters, Plug,
    PlugEnd, PlugTo, ReadPoint, Refusal, ResolvedValueConversion, Role, Side, Signature, SlotId,
    SlotType, ValueType, plug,
};
use std::borrow::Cow;
use std::collections::BTreeMap;
use utils::{OptionExt, Result, ResultExt, user_error};

/// How the code of an input reads what is wired into it ([`crate::Offer::application`]).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Application {
    /// As it is: a value as a value, a function as a function, or a single value as a constant
    /// function.
    #[default]
    Direct,
    /// A function whose values fit the input, which reads it at the point its own UiNode is
    /// evaluated at: its parameters become the UiNode's. Into an input of a function, whatever
    /// arguments its code calls it with.
    Lifted,
    /// A function whose parameter the values of an input playing an archetype part fit, called at
    /// the value the UiNode computes: the UiNode becomes that function, of what it computes at.
    ByDomainRule,
}

/// Whether an input plays an archetype's input part - a role input, which the domain rule applies
/// to (an Outline's shape, a blend's over and under) - or none.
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
    /// Where it is the subject whose alpha its UiNode's colours carry on
    /// ([`Interface::forwards_alpha_through`]), what its code reads of the colour lifted into it,
    /// once its alpha is taken off - read straight by a function computing a colour, which takes
    /// that alpha on: the ValueType step and the fit of the wire into it.
    pub straight_read_conversion: Option<ResolvedValueConversion>,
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
    /// [`Application::Direct`] for an input of data, which no code calls, and for one its code
    /// reads at no point ([`ReadPoint::NoPoint`]), which applies no function.
    pub fn application_of(&self, wired: &SlotType, dimension: Dimension) -> Application {
        match (self.leaf_in(dimension), wired.as_leaf()) {
            (Some(leaf), Some(wired))
                if leaf.carrier() == Carrier::Code && leaf.read_point == ReadPoint::ItsPoint =>
            {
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
                straight_read_conversion: None,
            }),
            _ => None,
        }
    }

    /// What its code applies of what a placement binding `bound_types` binds it to
    /// ([`Self::applied`]), with the encoding it solved for it, and whether it forwards its alpha.
    pub fn applied_at(&self, bound_types: &BoundTypes) -> Option<AppliedInput> {
        let applied = self.applied(bound_types.type_of(&self.id)?, bound_types.dimension())?;
        Some(AppliedInput {
            wired_encoding: bound_types.applied_encoding(&self.id),
            straight_read_conversion: (bound_types.alpha_forwarding())
                .filter(|forwarding| forwarding.subject == self.id)
                .map(|forwarding| forwarding.straight_read_conversion),
            ..applied
        })
    }
}

/// How the code of an input declared `declared`, of `kind`, reads `wired`: [`plug()`]'s answer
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
        // Bridged, it reads its bridge's last scene.
        Plug::Allowed(offer) | Plug::Bridged { offer, .. } => offer.application(),
        Plug::Refused(_) => Application::Direct,
    }
}

/// The type a function is lifted into an input of `declared`, its own value type, at: the input
/// in the function's form. Into a single value, any function; into a function, a function of a
/// point alone it lifts into ([`Form::lifts_into_function`]) - an image into a `Number -> Color`,
/// read at the point its reader is evaluated at, whatever arguments the reader's code calls it
/// with. `None` otherwise.
pub(crate) fn lifted_type(declared: &LeafType, wired: &LeafType) -> Option<LeafType> {
    let lifts = match (declared.form(), wired.form()) {
        (Form::Value, Form::Function { .. }) => true,
        // TODO(Functions) the point of the reader's dimension, not any position: a 3D image into
        // a 2D Brick's function input plugs here, refused only by its placement (`point_form`).
        (Form::Function { .. }, wired_form @ Form::Function { .. }) => {
            wired_form.is_function_of_a_point() && wired_form.lifts_into_function(declared.form())
        }
        _ => false,
    };
    lifts.then(|| declared.clone().in_form(wired.form().clone()))
}

/// The parameters of `wired`, a function into an input taking a function of `declared`, which no
/// lifting binds: all but its first position, where it lifts into `declared`
/// ([`Form::lifts_into_function`]); none otherwise.
pub(crate) fn parameters_besides_the_point(
    declared: &LeafType,
    wired: &LeafType,
) -> Vec<ValueType> {
    let Some(parameters) = wired.form().parameters() else {
        return Vec::new();
    };
    if !wired.form().lifts_into_function(declared.form()) {
        return Vec::new();
    }
    let mut point_seen = false;
    (parameters.value_types().iter().copied())
        .filter(|parameter| {
            let is_the_point = !point_seen && parameter.is_position();
            point_seen |= is_the_point;
            !is_the_point
        })
        .collect()
}

/// Whether the values of an input of `declared` fit the one parameter of `wired`, a function
/// called at them by the domain rule.
pub(crate) fn fits_the_domain_of(declared: &LeafType, wired: &LeafType) -> bool {
    let Form::Function { parameters } = wired.form() else {
        return false;
    };
    match (declared.form(), parameters.value_types()) {
        (Form::Value, [parameter]) => declared.value_type().is_subtype_of(parameter),
        _ => false,
    }
}

/// The form of a UiNode evaluated at `own`, its own parameters (none for a single value), whose
/// inputs `lifted`, each an id and the form of what is lifted into it, read at its point: the
/// point it is evaluated at - its own parameters, else the lifted ones' - which every function
/// lifted is a function of, the same ValueTypes in order. Lifting merges no parameters: a function
/// of anything else - a curve of a Number into a Disk's radius - is refused, a user error naming
/// both. See `337-Arguments Chosen by the Reader.md`.
pub fn point_form(own: &Form, lifted: &[(&SlotId, &Form)]) -> Result<Form> {
    let mut point: Option<(Option<&SlotId>, &Form)> = match own {
        Form::Function { .. } => Some((None, own)),
        Form::Value | Form::List => None,
    };
    for &(input, form) in lifted {
        let Some((first, first_point)) = point else {
            point = Some((Some(input), form));
            continue;
        };
        if form != first_point {
            let first = match first {
                Some(first) => {
                    format!("'{first}', a function of {}", parameters_label(first_point))
                }
                None => format!("its own point, of {}", parameters_label(first_point)),
            };
            return Err(user_error!(
                "'{input}' reads a function of {}, which is not the point {first} is evaluated at",
                parameters_label(form)
            )
            .fix(format!(
                "wire into '{input}' a function of {}, or a single value",
                parameters_label(first_point)
            )));
        }
    }
    Ok(point.map_or(Form::Value, |(_, form)| form.clone()))
}

/// The encoding code computing in `computed` gives its value in once its inputs are `applied`:
/// that of the function a domain input applies by the domain rule, which the UiNode becomes,
/// else `computed` - a colour premultiplied where a subject forwards its alpha, in its own space.
/// An internal error where no placement has solved that function's encoding
/// (`BoundTypes::applied_encoding`).
pub fn applied_code_encoding(
    computed: CodeEncoding,
    applied: &[AppliedInput],
) -> Result<CodeEncoding> {
    let Some(domain) =
        (applied.iter()).find(|input| input.application == Application::ByDomainRule)
    else {
        return Ok(if any_input_forwards_alpha(applied) {
            computed.with_alpha(AlphaEncoding::Premultiplied)
        } else {
            computed
        });
    };
    domain.wired_encoding.with_internal_context(|| {
        format!(
            "the encoding of the function wired into `{}`, applied by the domain rule, is unknown",
            domain.id
        )
    })
}

/// The type an output declared `declared` gives once its inputs are `applied`: the function a
/// domain input is called as, of what the UiNode computes at; else `declared` over the point its
/// lifted inputs read at ([`point_form`]) - a colour with alpha where a subject forwards its
/// alpha ([`AppliedInput::straight_read_conversion`]). A user error on two inputs read by the
/// domain rule, or one in a UiNode computing no single value of its parameter.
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
        let form = point_form(declared.form(), &lifted)?;
        verify_not_a_color_of_3d_points(declared, &form, &lifted)?;
        let forwarded = any_input_forwards_alpha(applied) && declared.value_type().is_color();
        return Ok(declared.clone().in_form(form).with_alpha_if(forwarded));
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
    point_form(function.form(), &lifted)?;
    Ok(function.clone())
}

/// Whether one of `applied` is a subject forwarding its alpha.
fn any_input_forwards_alpha(applied: &[AppliedInput]) -> bool {
    (applied.iter()).any(|input| input.straight_read_conversion.is_some())
}

/// Errs as the user's where lifting `lifted` makes an output declared `declared` a colour at each
/// point of 3D space, `form` a function of a `Position3D`: nothing reads one yet, a renderer of 3D
/// shapes taking the shape itself (a Laser Renderer's glow reads one distance, a 3D shape's
/// giving it no image).
fn verify_not_a_color_of_3d_points(
    declared: &LeafType,
    form: &Form,
    lifted: &[(&SlotId, &Form)],
) -> Result<()> {
    if !declared.value_type().is_color() || !form.is_function_of_a_position_3d() {
        return Ok(());
    }
    let inputs = (lifted.iter())
        .filter(|(_, lifted_form)| lifted_form.is_function_of_a_position_3d())
        .map(|(input, _)| format!("'{input}'"))
        .collect::<Vec<_>>()
        .join(" and ");
    Err(user_error!(
        "a function of a Position 3D is wired into {inputs}, which would make a colour at each point of 3D space: we do not support that yet"
    )
    .fix(format!("wire a 2D one into {inputs}, or draw the 3D shape with a renderer of 3D shapes")))
}

/// The parameters of `form`, for a user: a point form is always a function.
fn parameters_label(form: &Form) -> String {
    match form.parameters() {
        Some(parameters) => parameters.to_string(),
        None => "no parameter".to_owned(),
    }
}

/// A scene read as a function by a wire into a reader of one ([`Interface::read_as_function_by`]).
#[derive(Clone, PartialEq, Debug)]
pub struct ReadAsFunction {
    /// Its inputs taking the reader's parameters, in the reader's order.
    pub arguments: Vec<SlotId>,
    /// The function its one output computes of them.
    pub function_type: SlotType,
    /// That output, returning the function: the one output of the scene passed as it
    /// ([`Interface::as_function`]).
    pub returned: OutputSlotContract,
}

impl ReadAsFunction {
    /// The end of a wire reading it: its function, computed by code.
    pub fn plug_end(&self) -> PlugEnd<'_> {
        PlugEnd::of_output(&self.function_type, Some(&self.returned))
    }
}

/// What a wire from a scene into a reader of a function reads
/// ([`Interface::read_as_function_by`]).
#[derive(Clone, PartialEq, Debug)]
pub enum ReadAs {
    /// Its value: a constant function of it, or a function already.
    Value,
    Function(Box<ReadAsFunction>),
    /// Nothing: the reader takes a function the scene cannot be passed as.
    Blocked(Blocked),
}

/// What the user wired into each input of a placed scene, by its type: never what the scene's
/// UiNode owns, a default or a pick, which an argument replaces. Only these block passing it as a
/// function ([`Interface::read_as_function_by`]).
#[derive(Clone, PartialEq, Debug, Default)]
pub struct UsersWires(BTreeMap<SlotId, SlotType>);

impl UsersWires {
    pub fn new(wires: impl IntoIterator<Item = (SlotId, SlotType)>) -> Self {
        Self(wires.into_iter().collect())
    }

    /// The type of what the user wired into `input`.
    pub fn get(&self, input: &SlotId) -> Option<&SlotType> {
        self.0.get(input)
    }

    pub fn contains(&self, input: &SlotId) -> bool {
        self.0.contains_key(input)
    }
}

/// The scene a UiNode places, as what a wire out of its one output whole reads it as: its value,
/// or a function of some of its inputs.
#[derive(Clone, Debug)]
pub struct PassableScene<'a> {
    pub interface: &'a Interface,
    /// Its UiNode's, naming it where a reader refuses it.
    pub label: Cow<'a, str>,
    pub users_wires: &'a UsersWires,
}

impl PassableScene<'_> {
    /// The dimension the user's wires bind it to, as its placement binds it.
    pub fn dimension(&self) -> Result<Dimension> {
        let bound =
            (self.interface).bound_dimension(None, |input| self.users_wires.get(input).cloned())?;
        Ok(bound.unwrap_or_default())
    }

    /// The function a wire from it into `reader` reads it as
    /// ([`Interface::read_as_function_by`]); `None` where it reads its value. Refused where
    /// `reader` takes a function it cannot be passed as.
    pub fn read_by(
        &self,
        reader: &InputSlotContract,
    ) -> Result<std::result::Result<Option<ReadAsFunction>, Refusal>> {
        let read =
            (self.interface).read_as_function_by(reader, self.dimension()?, self.users_wires)?;
        Ok(match read {
            ReadAs::Value => Ok(None),
            ReadAs::Function(function) => Ok(Some(*function)),
            ReadAs::Blocked(blocked) => Err(Refusal::NotPassedAs {
                scene_label: self.label.clone().into_owned(),
                blocked,
            }),
        })
    }
}

impl Interface {
    /// It passed as `function`, read of it ([`Self::read_as_function_by`]): its inputs other than
    /// the function's arguments, and the output returning the function.
    pub fn as_function(&self, function: &ReadAsFunction) -> Interface {
        Interface {
            inputs: (self.inputs.iter())
                .filter(|input| !function.arguments.contains(&input.contract.id))
                .cloned()
                .collect(),
            outputs: vec![OutputSlot::new(function.returned.clone())],
        }
    }

    /// Its one output, where in `dimension` it is a single value its code computes: with that
    /// value's type and the encoding its code computes it in.
    fn computed_single_value_in(
        &self,
        dimension: Dimension,
    ) -> Option<(&OutputSlotContract, &LeafType, CodeEncoding)> {
        let [output] = self.outputs.as_slice() else {
            return None;
        };
        let leaf = output.contract.leaf_in(dimension)?;
        let encoding = leaf.code_encoding?;
        (*leaf.slot_type.form() == Form::Value).then_some((
            &output.contract,
            &leaf.slot_type,
            encoding,
        ))
    }

    /// The parameters of the function of its inputs `arguments` it is passed as in `dimension`
    /// ([`Self::as_function`]), each of its input's ValueType. An internal error on an argument it
    /// has no single-value input of.
    pub fn parameters_of(&self, arguments: &[SlotId], dimension: Dimension) -> Result<Parameters> {
        let parameters = (arguments.iter())
            .map(|argument| {
                let leaf = (self.input(argument.as_str()))
                    .and_then(|input| input.contract.leaf_in(dimension))
                    .filter(|leaf| *leaf.slot_type.form() == Form::Value)
                    .with_internal_context(|| {
                        format!(
                            "a scene passed as a function of `{argument}`, no single value it takes"
                        )
                    })?;
                Ok(*leaf.slot_type.value_type())
            })
            .collect::<Result<Vec<_>>>()?;
        Parameters::new(parameters)
            .internal_context("the parameters of a scene passed as a function")
    }

    /// The inputs whose code applies what `bound_types` binds them to ([`InputSlotContract::applied`]).
    pub fn applied_inputs(&self, bound_types: &BoundTypes) -> Vec<AppliedInput> {
        (self.positional_inputs())
            .filter_map(|input| input.contract.applied_at(bound_types))
            .collect()
    }

    /// What a wire from it, placed in `dimension`, into `reader` reads: where its one output is a
    /// single value its code computes, and `reader`'s code takes a function, the function of the
    /// inputs taking the function's parameters, as its signature picks them
    /// ([`Interface::arguments_for`]). Its value where no input takes a parameter - a constant
    /// function of it - or where a function the user wired into an input taking one value, lifted
    /// or called by the domain rule, or lifted into an input taking a function
    /// ([`Form::lifts_into_function`]), makes it a function already. Blocked where an argument would
    /// go into an input `users_wires` feeds, or one that cannot take it. An internal error where
    /// the inputs picked make no function.
    pub fn read_as_function_by(
        &self,
        reader: &InputSlotContract,
        dimension: Dimension,
        users_wires: &UsersWires,
    ) -> Result<ReadAs> {
        // The wire binds a reader following the dimension to that of the function: the first it
        // can be passed as is read.
        let read_functions: Vec<(&Form, &Parameters)> = reader.code_functions_read().collect();
        if read_functions.is_empty() {
            return Ok(ReadAs::Value);
        }
        let Some(computed) = self.computed_single_value_in(dimension) else {
            return Ok(ReadAs::Value);
        };
        // A function wired into an input taking one value, or lifted into one taking a function,
        // makes what it computes a function already.
        let applies_a_function = (self.inputs.iter()).any(|input| {
            let Some(wired) = users_wires.get(&input.contract.id) else {
                return false;
            };
            let takes_one_value = (input.contract.leaf_in(dimension))
                .is_some_and(|leaf| *leaf.slot_type.form() == Form::Value);
            let wires_a_function =
                (wired.as_leaf()).is_some_and(|wired| *wired.form() != Form::Value);
            (takes_one_value && wires_a_function)
                || input.contract.application_of(wired, dimension) == Application::Lifted
        });
        if applies_a_function {
            return Ok(ReadAs::Value);
        }
        let mut blocked = None;
        for (read_form, parameters) in read_functions {
            match self.arguments_for(&signature_of(parameters)?, users_wires) {
                Ok(arguments) => {
                    let arguments = (arguments.into_iter())
                        .map(|input| input.contract.id.clone())
                        .collect();
                    let function = self.passed_as(arguments, computed, dimension)?;
                    let fits = (function.function_type.as_leaf())
                        .is_some_and(|leaf| leaf.form().fits_into(read_form));
                    if fits {
                        return Ok(ReadAs::Function(Box::new(function)));
                    }
                }
                // A scene taking none of the parameters is read as its value, a constant
                // function.
                Err(Blocked::NoInputFor { .. }) => {}
                Err(reason) => {
                    blocked.get_or_insert(reason);
                }
            }
        }
        Ok(match blocked {
            Some(reason) => ReadAs::Blocked(reason),
            None => ReadAs::Value,
        })
    }

    /// It as the function of its inputs `arguments`, returned by the output computing a single
    /// value ([`Self::computed_single_value_in`]).
    fn passed_as(
        &self,
        arguments: Vec<SlotId>,
        (output, value_type, encoding): (&OutputSlotContract, &LeafType, CodeEncoding),
        dimension: Dimension,
    ) -> Result<ReadAsFunction> {
        let parameters = self.parameters_of(&arguments, dimension)?;
        let function = (value_type.clone()).in_form(Form::Function { parameters });
        Ok(ReadAsFunction {
            arguments,
            function_type: SlotType::Leaf(function.clone()),
            returned: OutputSlotContract::computed_by_code(output.id.clone(), function, encoding),
        })
    }
}

/// The signature a reader of a function of `parameters` calls it with: each an input of its
/// type, playing no role, named for its position (`parameter_0`), since a parameter has no name.
fn signature_of(parameters: &Parameters) -> Result<Signature> {
    let inputs = (parameters.value_types().iter().enumerate())
        .map(|(index, value_type)| {
            let id = SlotId::new(format!("parameter_{index}"))
                .internal_context("the id of a function's parameter")?;
            Ok(InputSlotContract::new(
                id,
                LeafType::single(*value_type),
                AcceptedEncodings::Any,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Signature {
        inputs,
        outputs: Vec::new(),
    })
}

#[cfg(test)]
mod tests;
