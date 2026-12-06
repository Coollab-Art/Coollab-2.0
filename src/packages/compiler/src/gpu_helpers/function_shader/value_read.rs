use crate::ir::{HirValueFunction, ValueFunctionType};
use crate::uniform_field::shader_type_of;
use crate::wgsl_composer::{CodeEnvironment, PartFunction, WgslComposer};
use runtime::gpu::encoding_conversion::EncodingConversion;
use slots::{AlphaEncoding, Encoding, Form, SubtypeReading, ValueType, ValueTypeStep};
use utils::{Result, unsupported_error};

/// `main`, the function computing `function`, read as `read`: called as a function where it is
/// constant, read as `read`'s ValueType ([`read_as_value_type`]) and converted to its encoding.
pub(super) fn read_as(
    composer: &mut WgslComposer,
    function: &HirValueFunction,
    main: PartFunction,
    read: &ValueFunctionType,
) -> Result<PartFunction> {
    let computed = function.computed_type();
    // A constant one called as a function ignores its arguments.
    let called = if computed.form != Form::Value || read.form == Form::Value {
        main
    } else {
        let wrapper = ValueFunctionType {
            encoding: computed.encoding,
            form: read.form.clone(),
        }
        .wgsl_function_returning("constant", "computed()")?;
        composer
            .add_part(
                &wrapper,
                &[("computed", main.into())],
                &CodeEnvironment::none(),
            )?
            .function("constant")?
    };
    let (called, encoding) = read_as_value_type(composer, called, computed.encoding, read)?;
    if encoding == read.encoding {
        return Ok(called);
    }
    let converted = conversion_wgsl(
        &encoding,
        &read.encoding,
        &format!("computed({})", read.wgsl_argument_list()?),
    )?;
    composer
        .add_part(
            &read.wgsl_function_returning("converted", &converted)?,
            &[("computed", called.into())],
            &CodeEnvironment::none(),
        )?
        .function("converted")
}

/// The encoding a shape drawn, or an opacity read as a colour, is computed in: white at that
/// alpha ([`white_at_alpha_wgsl`]).
// TODO(Conversions) told the encoding its consumer reads, a conversion could write it directly -
// `vec4f(1.0, 1.0, 1.0, alpha)` for a straight one - instead of being followed by an encoding
// conversion dividing by its alpha: worth measuring first, the shader compiler may fold it already.
pub(crate) const WHITE_AT_ALPHA_ENCODING: Encoding =
    Encoding::linear_float_color(AlphaEncoding::Premultiplied);

/// White at the alpha `alpha`, an `f32` expression, in [`WHITE_AT_ALPHA_ENCODING`].
pub(crate) fn white_at_alpha_wgsl(alpha: &str) -> String {
    format!("vec4f({alpha})")
}

/// How a ValueFunction's code computing one ValueType is read as another ([`ValueRead::of`]).
enum ValueRead {
    /// Its values as they are, in its own encoding.
    AsComputed(Encoding),
    /// A shape drawn, in [`WHITE_AT_ALPHA_ENCODING`]: its coverage of each point.
    Drawn,
    /// An opacity read as a colour (`SubtypeReading::WhiteAtAlpha`), in
    /// [`WHITE_AT_ALPHA_ENCODING`].
    WhiteAtAlpha,
}

impl ValueRead {
    /// How a ValueFunction computing `computed` is read as a `value_type`: as it is when of that
    /// ValueType - or of a colour ValueType read as another, which its encoding conversion shows
    /// as one - else an opacity as white at that alpha (`SubtypeReading::WhiteAtAlpha`), or as the
    /// step between the two ValueTypes says (`ValueTypeStep::between`): a shape drawn. Errs on a step no shader takes by itself:
    /// a conversion its wire chooses is a ValueFunction of its own (`convert_function_with`).
    /// Composed here rather than by `insert_conversions`, which runs once every ValueFunction is
    /// spliced (`308-Called and Inlined Scenes.md`).
    fn of(computed: &Encoding, value_type: ValueType) -> Result<Self> {
        let from = computed.value_type();
        if from == value_type || (from.is_color() && value_type.is_color()) {
            return Ok(ValueRead::AsComputed(*computed));
        }
        if from.subtype_reading(value_type) == Some(SubtypeReading::WhiteAtAlpha) {
            return Ok(ValueRead::WhiteAtAlpha);
        }
        match ValueTypeStep::between(&from, &value_type) {
            Some(ValueTypeStep::Drawn) => Ok(ValueRead::Drawn),
            step => Err(unsupported_error!(
                "reading a function computing a {} as one computing a {}, through {step:?}",
                from.label(),
                value_type.label()
            )),
        }
    }

    fn encoding(&self) -> Encoding {
        match self {
            ValueRead::AsComputed(encoding) => *encoding,
            ValueRead::Drawn | ValueRead::WhiteAtAlpha => WHITE_AT_ALPHA_ENCODING,
        }
    }
}

/// The encoding a ValueFunction computing `computed` gives once read as a `value_type`
/// ([`ValueRead::of`]), which is then converted to the encoding it is read in.
pub(crate) fn encoding_read_as(computed: &Encoding, value_type: ValueType) -> Result<Encoding> {
    Ok(ValueRead::of(computed, value_type)?.encoding())
}

/// `called`, computing `computed`, read as a value of `read`'s ValueType ([`ValueRead::of`]): the
/// part reading it so - itself, a shape drawn antialiased over one pixel, or an opacity as white at
/// that alpha - and the encoding it gives.
fn read_as_value_type(
    composer: &mut WgslComposer,
    called: PartFunction,
    computed: Encoding,
    read: &ValueFunctionType,
) -> Result<(PartFunction, Encoding)> {
    let value_read = ValueRead::of(&computed, read.encoding.value_type())?;
    let arguments = read.wgsl_argument_list()?;
    let (helpers, expression) = match value_read {
        ValueRead::AsComputed(encoding) => return Ok((called, encoding)),
        // The footprint, the width of its edge: a true distance moves by as much over it. Set by
        // the entry point, so the fill composes anywhere - in non-uniform control flow, in a
        // compute kernel - which a derivative here could not. The floor guards against a
        // degenerate one.
        ValueRead::Drawn => (
            "fn coverage(distance: f32) -> f32 { return clamp(0.5 - distance / max(footprint(), 1e-6), 0.0, 1.0); }",
            format!("vec4f(coverage(computed({arguments})))"),
        ),
        ValueRead::WhiteAtAlpha => ("", white_at_alpha_wgsl(&format!("computed({arguments})"))),
    };
    let encoding = value_read.encoding();
    let wgsl = ValueFunctionType {
        encoding,
        form: read.form.clone(),
    }
    .wgsl_function_returning("as_colour", &expression)?;
    let as_colour = composer
        .add_part(
            &format!("{helpers}\n{wgsl}"),
            &[("computed", called.into())],
            &CodeEnvironment::none(),
        )?
        .function("as_colour")?;
    Ok((as_colour, encoding))
}

/// `expression`, a value of `from`, as one of `to`: in the same WGSL type, a change of width
/// alone is none in a shader.
fn conversion_wgsl(from: &Encoding, to: &Encoding, expression: &str) -> Result<String> {
    match EncodingConversion::between(from, to)? {
        EncodingConversion::Components if shader_type_of(from)? == shader_type_of(to)? => {
            Ok(expression.to_owned())
        }
        conversion => conversion.wgsl(expression),
    }
}
