use crate::ir::{
    HirValueFunction, ValueFunctionInput, ValueFunctionType, argument_name, conversion_body_wgsl,
    linear_light_of, parameter_shader_type,
};
use crate::uniform_field::shader_type_of_code;
use crate::wgsl_composer::{CodeEnvironment, PartFunction, PartItem, PartNames, WgslComposer};
use runtime::gpu::shader_type::ShaderType;
use slots::{
    AlphaEncoding, Application, CodeEncoding, ResolvedConversion, ResolvedValueConversion,
    ValueType,
};
use std::collections::HashMap;
use utils::{OptionExt, Result, internal_error, unsupported_error};

/// The part computing `function` where it is placed, each of its inputs bound to the function
/// `bound` names, and its Tables' `accessors` to their names: its own code alone, or - where a
/// function is lifted into an input or called by the domain rule, or it is passed as a function of
/// some of its inputs - wrapped by an entry taking the parameters it computes over. The entry
/// keeps them in private variables of this instance, which each input reads at the point its own
/// UiNode is evaluated at wherever its code calls it - inside a helper, a loop - without rewriting
/// that code (`315-Lifting and the Domain Rule.md`). A subject forwarding its alpha is evaluated
/// once there, its colour read straight, and what it computes takes that alpha
/// ([`add_subject_part`]).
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
    let mut subject = None;
    for input in &function.inputs {
        let name = input.id.as_str();
        let read_by_author = match (input.application, input.forwarded_alpha) {
            (Application::Direct, _) => bound_to(name)?,
            (Application::Lifted, Some(conversion)) => {
                let part = add_subject_part(
                    composer,
                    input,
                    conversion,
                    bound_to(name)?,
                    &parameters,
                    &getters,
                )?;
                let read = part.function("lifted")?;
                subject = Some(part);
                read
            }
            (Application::Lifted, None) => {
                add_lifted_part(composer, input, bound_to(name)?, &parameters, &getters)?
            }
            // It reads the point its UiNode is evaluated at, what is wired then called at what
            // its code computes from it.
            (Application::ByDomainRule, _) => getter(0, &input.reads, name)?,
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
    add_entry(
        composer,
        function,
        main,
        &point,
        subject.as_ref(),
        &parameters,
        bound_to,
    )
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
    let (call, lifted_bound) = lifted_call(input, wired, parameters, getters)?;
    // Typed as the input its code calls: it takes the arguments the code passes and ignores them,
    // so an image lifted into a `Number -> Color` is read at the point.
    let lifted = ValueFunctionType {
        encoding: read.encoding,
        form: input.reads.form.clone(),
    }
    .wgsl_function_returning("lifted", &call)?;
    composer
        .add_part(&lifted, &lifted_bound, &CodeEnvironment::none())?
        .function("lifted")
}

/// The part reading `input`, the subject whose alpha its ValueFunction forwards, its colour lifted
/// into it bound to `wired` - premultiplied, in linear light: `set_subject` evaluates it once at
/// the point its UiNode is evaluated at, `subject_alpha` gives its alpha, and `lifted`, what its
/// code calls, the colour it emits, read straight - unpremultiplied, black where it is
/// transparent - then converted as `conversion` says into what its code reads.
fn add_subject_part(
    composer: &mut WgslComposer,
    input: &ValueFunctionInput,
    conversion: ResolvedValueConversion,
    wired: PartFunction,
    parameters: &[ValueType],
    getters: &[PartFunction],
) -> Result<PartNames> {
    let colour_type = input.wired_type()?.encoding.value_type();
    let opaque = linear_light_of(colour_type, AlphaEncoding::Opaque)?;
    let CodeEncoding::Fixed(reads) = input.reads.encoding else {
        return Err(unsupported_error!(
            "forwarding the alpha of `{}`, read in a colour space known only at runtime",
            input.id
        ));
    };
    let (call, bound) = lifted_call(input, wired, parameters, getters)?;
    let conversion = ResolvedConversion {
        alpha: None,
        value: conversion,
    };
    let read = ValueFunctionType {
        encoding: input.reads.encoding,
        form: input.reads.form.clone(),
    }
    .wgsl_function(
        "lifted",
        &format!(
            "let computed = subject_read_straight(); {}",
            conversion_body_wgsl(&conversion, &opaque, &reads, "computed")?
        ),
    )?;
    let wgsl = format!(
        "var<private> subject_value: vec4f;
fn set_subject() {{ subject_value = {call}; }}
fn subject_alpha() -> f32 {{ return subject_value.a; }}
fn subject_read_straight() -> vec4f {{
    let alpha = subject_value.a;
    return vec4f(select(vec3f(0.0), subject_value.rgb / alpha, alpha > 0.0), 1.0);
}}
{read}"
    );
    composer.add_part(&wgsl, &bound, &CodeEnvironment::none())
}

/// The call of `input`'s lifted function, bound to `wired`, at the point its UiNode is evaluated
/// at, and what it binds: `wired`, and the getters of the `parameters` it computes over it reads,
/// among `getters`.
fn lifted_call(
    input: &ValueFunctionInput,
    wired: PartFunction,
    parameters: &[ValueType],
    getters: &[PartFunction],
) -> Result<(String, Vec<(String, PartItem)>)> {
    let indices = parameter_indices(parameters, &input.wired_type()?.parameter_value_types())?;
    let names: Vec<String> = (0..indices.len())
        .map(|index| format!("lifted_argument_{index}"))
        .collect();
    let call = format!(
        "wired({})",
        (names.iter().map(|name| format!("{name}()")))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let mut bound: Vec<(String, PartItem)> = vec![("wired".to_owned(), wired.into())];
    for (name, index) in names.into_iter().zip(indices) {
        let getter = *getters
            .get(index)
            .with_internal_context(|| format!("no getter of the parameter {index}"))?;
        bound.push((name, getter.into()));
    }
    Ok((call, bound))
}

/// The entry of `function` placed, `main` computing it once its inputs are bound: it sets the
/// point of `point` from its arguments, the `parameters` it computes over, evaluates its
/// `subject` there where it forwards its alpha, calls `main` at its own, and calls the function
/// wired into its domain input, bound by `bound_to`, at the result - or gives the result the
/// subject's alpha ([`forwarded_alpha_wgsl`]).
fn add_entry(
    composer: &mut WgslComposer,
    function: &HirValueFunction,
    main: PartFunction,
    point: &PartNames,
    subject: Option<&PartNames>,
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
    let set_point = format!("set_point({});", computed.wgsl_argument_list()?);
    let body = match subject {
        Some(subject) => {
            if function.domain_input().is_some() {
                return Err(internal_error!(
                    "a ValueFunction forwarding the alpha of its subject called by the domain rule"
                ));
            }
            entry_bound.push(("set_subject".to_owned(), subject.function("set_subject")?.into()));
            entry_bound.push((
                "subject_alpha".to_owned(),
                subject.function("subject_alpha")?.into(),
            ));
            format!(
                "{set_point} set_subject(); let computed = {result}; {}",
                forwarded_alpha_wgsl(function, "computed")?
            )
        }
        None => format!("{set_point} return {result};"),
    };
    let entry = computed.wgsl_function("at", &body)?;
    composer
        .add_part(&entry, &entry_bound, &CodeEnvironment::none())?
        .function("at")
}

/// The statements returning `computed`, the colour `function` declares it computes, with the alpha
/// of its subject (`subject_alpha()`) - times its own where it declares one - clamped into [0, 1],
/// and premultiplied: what it computes where it forwards its alpha
/// (`slots::CodeEncoding::with_forwarded_alpha`).
fn forwarded_alpha_wgsl(function: &HirValueFunction, computed: &str) -> Result<String> {
    let declared = function.declared_type().encoding;
    if shader_type_of_code(&declared)? != ShaderType::Vec4F32 {
        return Err(internal_error!(
            "a ValueFunction computing a {:?} forwards the alpha of its subject",
            declared
        ));
    }
    let own_alpha = declared.alpha().with_internal_context(|| {
        format!("a ValueFunction computing a {declared:?}, no colour, forwards an alpha")
    })?;
    let premultiplied = |straight: &str| {
        format!("return vec4f({straight} * alpha, alpha);")
    };
    Ok(match own_alpha {
        AlphaEncoding::Opaque => format!(
            "let alpha = clamp(subject_alpha(), 0.0, 1.0); {}",
            premultiplied(&format!("{computed}.rgb"))
        ),
        AlphaEncoding::Straight => format!(
            "let alpha = clamp({computed}.a * subject_alpha(), 0.0, 1.0); {}",
            premultiplied(&format!("{computed}.rgb"))
        ),
        AlphaEncoding::Premultiplied => format!(
            "let alpha = clamp({computed}.a * subject_alpha(), 0.0, 1.0); {}",
            premultiplied(&format!(
                "select(vec3f(0.0), {computed}.rgb / {computed}.a, {computed}.a != 0.0)"
            ))
        ),
    })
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
