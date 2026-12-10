use crate::ir::{
    HirValueFunction, ValueFunctionInput, ValueFunctionType, argument_name, parameter_shader_type,
};
use crate::uniform_field::shader_type_of_code;
use crate::wgsl_composer::{CodeEnvironment, PartFunction, PartItem, PartNames, WgslComposer};
use slots::{Application, ValueType};
use std::collections::HashMap;
use utils::{OptionExt, Result, unsupported_error};

/// The part computing `function` where it is placed, each of its inputs bound to the function
/// `bound` names, and its Tables' `accessors` to their names: its own code alone, or - where a
/// function is lifted into an input or called by the domain rule, or it is passed as a function of
/// some of its inputs - wrapped by an entry taking the parameters it computes over. The entry
/// keeps them in private variables of this instance, which each input reads at the point its own
/// UiNode is evaluated at wherever its code calls it - inside a helper, a loop - without rewriting
/// that code (`315-Lifting and the Domain Rule.md`).
pub(super) fn add_placed_function(
    composer: &mut WgslComposer,
    function: &HirValueFunction,
    bound: &[(String, PartFunction)],
    accessors: &[(String, PartItem)],
) -> Result<PartFunction> {
    let is_applied = (function.inputs.iter()).any(|input| input.application != Application::Direct);
    if !is_applied && function.argument_inputs.is_empty() {
        let all_bound: Vec<(String, PartItem)> = (bound.iter())
            .map(|(name, function)| (name.clone(), PartItem::from(*function)))
            .chain(accessors.iter().cloned())
            .collect();
        // Verified here, off the UI thread, by the composition that parses it anyway.
        let part = composer.add_part(function.wgsl(), &all_bound, function.environment())?;
        return function.verify_signature(composer, &part);
    }
    let bound_to = |name: &str| {
        (bound.iter())
            .find(|(id, _)| id == name)
            .map(|(_, part)| *part)
            .with_internal_context(|| format!("nothing is bound to `{name}`"))
    };
    let parameters = function.computed_type().parameter_value_types();
    let point = add_point_part(composer, &parameters)?;
    let getters = (0..parameters.len())
        .map(|index| point.function(&format!("point_{index}")))
        .collect::<Result<Vec<_>>>()?;
    // The getter of the `index`-th parameter, read by `input` as `read`.
    let getter = |index: usize, read: &ValueFunctionType, input: &str| {
        let value_type = *parameters
            .get(index)
            .with_internal_context(|| format!("no parameter for `{input}` to read"))?;
        if shader_type_of_code(&read.encoding)? != parameter_shader_type(value_type)? {
            return Err(unsupported_error!(
                "reading a parameter, a {}, as `{input}`, a {}",
                value_type.label(),
                read.encoding.value_type().label()
            ));
        }
        (getters.get(index).copied())
            .with_internal_context(|| format!("no getter of the parameter `{input}` reads"))
    };

    let mut author_bound: Vec<(String, PartItem)> =
        Vec::with_capacity(bound.len() + function.argument_inputs.len() + accessors.len());
    for input in &function.inputs {
        let name = input.id.as_str();
        let read_by_author = match input.application {
            Application::Direct => bound_to(name)?,
            Application::Lifted => {
                add_lifted_part(composer, input, bound_to(name)?, &parameters, &getters)?
            }
            // It reads the point its UiNode is evaluated at, what is wired then called at what
            // its code computes from it.
            Application::ByDomainRule => getter(0, &input.reads, name)?,
        };
        author_bound.push((name.to_owned(), read_by_author.into()));
    }
    for (index, argument) in function.argument_inputs.iter().enumerate() {
        author_bound.push((
            argument.id.to_string(),
            getter(index, &argument.reads, argument.id.as_str())?.into(),
        ));
    }
    author_bound.extend(accessors.iter().cloned());
    let part = composer.add_part(function.wgsl(), &author_bound, function.environment())?;
    let main = function.verify_signature(composer, &part)?;
    add_entry(composer, function, main, &point, &parameters, bound_to)
}

/// The part reading `input`'s lifted function, bound to `wired`, at the point its UiNode is
/// evaluated at: `getters` read each of the `parameters` it computes over.
fn add_lifted_part(
    composer: &mut WgslComposer,
    input: &ValueFunctionInput,
    wired: PartFunction,
    parameters: &[ValueType],
    getters: &[PartFunction],
) -> Result<PartFunction> {
    let read = input.wired_type()?;
    let indices = parameter_indices(parameters, &read.parameter_value_types())?;
    let names: Vec<String> = (0..indices.len())
        .map(|index| format!("lifted_argument_{index}"))
        .collect();
    // Typed as the input its code calls: it takes the arguments the code passes and ignores them,
    // so an image lifted into a `Number -> Color` is read at the point.
    let lifted = ValueFunctionType {
        encoding: read.encoding,
        form: input.reads.form.clone(),
    }
    .wgsl_function_returning(
        "lifted",
        &format!(
            "wired({})",
            (names.iter().map(|name| format!("{name}()")))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    )?;
    let mut lifted_bound: Vec<(String, PartItem)> = vec![("wired".to_owned(), wired.into())];
    for (name, index) in names.into_iter().zip(indices) {
        let getter = *getters
            .get(index)
            .with_internal_context(|| format!("no getter of the parameter {index}"))?;
        lifted_bound.push((name, getter.into()));
    }
    composer
        .add_part(&lifted, &lifted_bound, &CodeEnvironment::none())?
        .function("lifted")
}

/// The entry of `function` placed, `main` computing it once its inputs are bound: it sets the
/// point of `point` from its arguments, the `parameters` it computes over, calls `main` at its
/// own, and calls the function wired into its domain input, bound by `bound_to`, at the result.
fn add_entry(
    composer: &mut WgslComposer,
    function: &HirValueFunction,
    main: PartFunction,
    point: &PartNames,
    parameters: &[ValueType],
    bound_to: impl Fn(&str) -> Result<PartFunction>,
) -> Result<PartFunction> {
    let computed = function.computed_type();
    let own_parameters = function.declared_type().parameter_value_types();
    let own_arguments = (parameter_indices(parameters, &own_parameters)?.into_iter())
        .map(argument_name)
        .collect::<Vec<_>>()
        .join(", ");
    let mut entry_bound: Vec<(String, PartItem)> = vec![
        ("set_point".to_owned(), point.function("set_point")?.into()),
        ("main".to_owned(), main.into()),
    ];
    let mut result = format!("main({own_arguments})");
    if let Some(input) = function.domain_input() {
        entry_bound.push(("wired".to_owned(), bound_to(input.id.as_str())?.into()));
        result = format!("wired({result})");
    }
    let entry = computed.wgsl_function(
        "at",
        &format!(
            "set_point({}); return {result};",
            computed.wgsl_argument_list()?
        ),
    )?;
    composer
        .add_part(&entry, &entry_bound, &CodeEnvironment::none())?
        .function("at")
}

/// A part keeping a point of `parameters`, a private variable each: `set_point` sets them all,
/// `point_<index>` reads one.
fn add_point_part(composer: &mut WgslComposer, parameters: &[ValueType]) -> Result<PartNames> {
    let mut wgsl = String::new();
    let mut arguments = Vec::with_capacity(parameters.len());
    let mut assignments = String::new();
    for (index, value_type) in parameters.iter().enumerate() {
        let ty = parameter_shader_type(*value_type)?.wgsl();
        wgsl += &format!(
            "var<private> point_value_{index}: {ty};
fn point_{index}() -> {ty} {{ return point_value_{index}; }}
"
        );
        let argument = argument_name(index);
        arguments.push(format!("{argument}: {ty}"));
        assignments += &format!("point_value_{index} = {argument}; ");
    }
    wgsl += &format!("fn set_point({}) {{ {assignments}}}", arguments.join(", "));
    composer.add_part(&wgsl, &[], &CodeEnvironment::none())
}

/// The index in `parameters`, those a node computes over, of each of `read`, those of a function
/// it reads: each ValueType's n-th one there - in order, as every function lifted is one of the
/// point (`slots::point_form`).
fn parameter_indices(parameters: &[ValueType], read: &[ValueType]) -> Result<Vec<usize>> {
    let mut seen: HashMap<ValueType, usize> = HashMap::new();
    (read.iter())
        .map(|value_type| {
            let occurrence = seen.entry(*value_type).or_insert(0);
            let index = (parameters.iter().enumerate())
                .filter(|(_, parameter)| *parameter == value_type)
                .nth(*occurrence)
                .map(|(index, _)| index)
                .with_internal_context(|| {
                    format!("the node computes over no {} for it", value_type.label())
                })?;
            *occurrence += 1;
            Ok(index)
        })
        .collect()
}
