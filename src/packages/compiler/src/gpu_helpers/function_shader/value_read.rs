use crate::ir::{HirValueFunction, ValueFunctionType};
use crate::wgsl_composer::{CodeEnvironment, PartFunction, WgslComposer};
use runtime::gpu::encoding_conversion::EncodingConversion;
use runtime::gpu::texel_conversion::{TexelConversion, converted_by_flags_wgsl};
use slots::{
    AlphaEncoding, CodeEncoding, ColorLosses, ColorSpace, Encoding, Form, SubtypeReading,
    ValueType, ValueTypeStep,
};
use utils::{OptionExt, Result, internal_error, unsupported_error};

/// The spaces of the colours a conversion reads and gives, where known only at runtime: each a
/// WGSL expression of the number of a `ColorSpace` Enum's option (`CodeEncoding::possible_encodings`).
#[derive(Clone, Copy, Default)]
pub(super) struct RuntimeSpaces<'a> {
    pub(super) from: Option<&'a str>,
    pub(super) to: Option<&'a str>,
}

/// `main`, the function computing `function`, read as `read`: called as a function where it is
/// constant, read as `read`'s ValueType ([`read_as_value_type`]) and converted to its encoding,
/// the spaces known only at runtime read from `spaces`.
pub(super) fn read_as(
    composer: &mut WgslComposer,
    function: &HirValueFunction,
    main: PartFunction,
    read: &ValueFunctionType,
    spaces: RuntimeSpaces,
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
                &[("computed".to_owned(), main.into())],
                &CodeEnvironment::none(),
            )?
            .function("constant")?
    };
    let (called, encoding) = read_as_value_type(composer, called, computed.encoding, read)?;
    // Drawn, or white at an alpha, it is no longer in the space its input names.
    let spaces = RuntimeSpaces {
        from: spaces.from.filter(|_| encoding.fixed().is_none()),
        ..spaces
    };
    converted(composer, called, encoding, read, spaces)
}

/// `called`, a function of `read`'s parameters computing values of `from`, converted into
/// `read`'s encoding: the spaces known only at runtime read from `spaces`, by the flags of each
/// pair of encodings `from` and `read` may be in ([`converted_by_flags_wgsl`]).
pub(super) fn converted(
    composer: &mut WgslComposer,
    called: PartFunction,
    from: CodeEncoding,
    read: &ValueFunctionType,
    spaces: RuntimeSpaces,
) -> Result<PartFunction> {
    if from == read.encoding && spaces.from == spaces.to {
        return Ok(called);
    }
    let computed = format!("computed({})", read.wgsl_argument_list()?);
    if let (CodeEncoding::Fixed(from), CodeEncoding::Fixed(to)) = (from, read.encoding) {
        let body = format!(
            "return {};",
            EncodingConversion::between(&from, &to)?.wgsl(&computed)?
        );
        return add_converting_part(composer, called, read, &body, &[]);
    }
    let from_space = runtime_space(&from, spaces.from, Side::Read)?;
    let to_space = runtime_space(&read.encoding, spaces.to, Side::Given)?;
    let converted = flags_switch_wgsl(&from, &read.encoding, from_space, to_space, &computed)?;
    let by_flags = composer
        .add_part(converted_by_flags_wgsl(), &[], &CodeEnvironment::none())?
        .function("converted_by_flags")?;
    add_converting_part(
        composer,
        called,
        read,
        &converted,
        &[("converted_by_flags".to_owned(), by_flags)],
    )
}

/// Which side of a conversion a colour is on.
#[derive(Clone, Copy, Debug)]
enum Side {
    /// The colour it reads.
    Read,
    /// The colour it gives.
    Given,
}

/// The space `encoding`, on the `side` of a conversion, is in, read from `space` where known only
/// at runtime: `None` when it is fixed. An internal error for one known only at runtime but read
/// from nowhere.
fn runtime_space<'a>(
    encoding: &CodeEncoding,
    space: Option<&'a str>,
    side: Side,
) -> Result<Option<&'a str>> {
    match encoding {
        CodeEncoding::Fixed(_) => Ok(None),
        CodeEncoding::ColorSpaceAtRuntime { .. } => space.map(Some).with_internal_context(|| {
            let verb = match side {
                Side::Read => "reads",
                Side::Given => "gives",
            };
            format!("the space of the colour a conversion {verb} is known only at runtime, but read from no input")
        }),
    }
}

/// A part `fn converted` of `read`, of body `body`, which reads `computed` - `called` - and the
/// functions of `bound`.
fn add_converting_part(
    composer: &mut WgslComposer,
    called: PartFunction,
    read: &ValueFunctionType,
    body: &str,
    bound: &[(String, PartFunction)],
) -> Result<PartFunction> {
    let bound: Vec<_> = std::iter::once(("computed".to_owned(), called.into()))
        .chain(
            bound
                .iter()
                .map(|(name, part)| (name.clone(), (*part).into())),
        )
        .collect();
    composer
        .add_part(
            &read.wgsl_function("converted", body)?,
            &bound,
            &CodeEnvironment::none(),
        )?
        .function("converted")
}

/// The WGSL body returning `computed`, a colour of `from`, converted into `to`, one of either known
/// only at runtime from the number of a `ColorSpace` Enum's option, `from_space` or `to_space`: by
/// the flags of each pair of encodings they may be in, picked by a `switch` on those numbers.
pub(crate) fn flags_switch_wgsl(
    from: &CodeEncoding,
    to: &CodeEncoding,
    from_space: Option<&str>,
    to_space: Option<&str>,
    computed: &str,
) -> Result<String> {
    let (from_possible, to_possible) = (from.possible_encodings(), to.possible_encodings());
    // A `switch`, not an array declared in the function and indexed by the number: WARP and a
    // hardware GPU each read such an array differently, while a `switch` renders alike on both
    // (`fractalized_colors`, `png_mixed_toward_transparent`).
    let mut cases = String::new();
    for (index, (from, to)) in from_possible
        .iter()
        .flat_map(|from| to_possible.iter().map(move |to| (from, to)))
        .enumerate()
    {
        let [per_texel, after_filtering] =
            TexelConversion::between(from, to, ColorLosses::default())?.flags();
        cases += &format!(
            "        case {index}u: {{ flags = vec2<u32>({per_texel}u, {after_filtering}u); }}\n"
        );
    }
    let number = |space: Option<&str>| space.map(|space| format!("u32({space})"));
    let index = match (number(from_space), number(to_space)) {
        (Some(from), Some(to)) => format!("{from} * {}u + {to}", to_possible.len()),
        (Some(space), None) | (None, Some(space)) => space,
        (None, None) => {
            return Err(internal_error!(
                "a conversion by flags of colours whose spaces are both known"
            ));
        }
    };
    // A colour is a `vec4<f32>`, with alpha or not (`ShaderType::of_stored`): its alpha is 1 where
    // it has none. The `default` arm is never taken: the options are generated, so no number is
    // past the last.
    Ok(format!(
        r"var flags = vec2<u32>(0u);
    switch {index} {{
{cases}        default: {{}}
    }}
    return converted_by_flags({computed}, flags);"
    ))
}

/// The encoding a shape drawn as a colour, or an opacity read as one, is computed in: white at that
/// alpha ([`white_at_alpha_wgsl`]).
// TODO(Conversions) told the encoding its consumer reads, a conversion could write it directly -
// `vec4f(1.0, 1.0, 1.0, alpha)` for a straight one - instead of being followed by an encoding
// conversion dividing by its alpha: worth measuring first, the shader compiler may fold it already.
pub(crate) const WHITE_AT_ALPHA_ENCODING: Encoding =
    Encoding::linear_color(AlphaEncoding::Premultiplied);

/// White at the alpha `alpha`, an expression of a number, in [`WHITE_AT_ALPHA_ENCODING`].
fn white_at_alpha_wgsl(alpha: &str) -> String {
    format!("vec4f(f32({alpha}))")
}

/// The encoding a level read as a colour is computed in: the opaque grey of that Oklab lightness
/// ([`grey_wgsl`]).
const GREY_ENCODING: Encoding = Encoding::color(ColorSpace::Oklab, AlphaEncoding::Straight);

/// The opaque grey of the level `level`, an expression of a number, in [`GREY_ENCODING`].
fn grey_wgsl(level: &str) -> String {
    format!("vec4f(f32({level}), 0.0, 0.0, 1.0)")
}

/// The colour a single value is read as where `reading` reads it as one: the encoding of that
/// colour, and what writes its WGSL from an expression of the value - an opacity white at that
/// alpha, a level the opaque grey of that Oklab lightness. `None` for a value kept as it is.
pub(crate) fn subtype_read_as_colour(reading: SubtypeReading) -> Option<(Encoding, WgslOf)> {
    match reading {
        SubtypeReading::WhiteAtAlpha => Some((WHITE_AT_ALPHA_ENCODING, white_at_alpha_wgsl)),
        SubtypeReading::Grey => Some((GREY_ENCODING, grey_wgsl)),
        SubtypeReading::Kept => None,
    }
}

/// What writes a colour's WGSL from an expression of the value it is read from.
pub(crate) type WgslOf = fn(&str) -> String;

/// How a ValueFunction's code computing one ValueType is read as another ([`ValueRead::of`]).
enum ValueRead {
    /// Its values as they are, in its own encoding.
    AsComputed(CodeEncoding),
    /// A shape drawn into its coverage of each point, an opacity, read as an opacity is
    /// ([`coverage_read_as`]): in this encoding, its WGSL written from the coverage's
    /// (`350-Shapes Read as Numbers.md`).
    Drawn(Encoding, WgslOf),
    /// A subtype of the colour read as one ([`subtype_read_as_colour`]): in this encoding, its
    /// WGSL written from the value's.
    Subtype(Encoding, WgslOf),
}

impl ValueRead {
    /// How a ValueFunction computing `computed` is read as a `value_type`: as it is when of that
    /// ValueType - or of a colour ValueType read as another, which its encoding conversion shows
    /// as one - else an opacity as white at that alpha (`SubtypeReading::WhiteAtAlpha`), a level
    /// as a grey (`SubtypeReading::Grey`), or as the step between the two ValueTypes says
    /// (`ValueTypeStep::between`): a shape drawn. `None` for a step no shader takes by itself: a
    /// conversion its wire chooses is a ValueFunction of its own (`convert_function_with`).
    /// Composed here rather than by `insert_conversions`, which runs once every ValueFunction is
    /// spliced (`329-Functions Across Calls.md`).
    fn of(computed: &CodeEncoding, value_type: ValueType) -> Result<Option<Self>> {
        let from = computed.value_type();
        if from == value_type || (from.is_color() && value_type.is_color()) {
            return Ok(Some(ValueRead::AsComputed(*computed)));
        }
        let colour = (from.subtype_reading(value_type)).and_then(subtype_read_as_colour);
        if let Some((encoding, wgsl)) = colour {
            return Ok(Some(ValueRead::Subtype(encoding, wgsl)));
        }
        // Evaluated over a footprint, as a function of a position is.
        match ValueTypeStep::between(&from, &Form::FUNCTION_OF_A_POSITION_2D, &value_type) {
            Some(ValueTypeStep::Drawn) => {
                let (encoding, wgsl) = coverage_read_as(value_type)?;
                Ok(Some(ValueRead::Drawn(encoding, wgsl)))
            }
            _ => Ok(None),
        }
    }

    /// [`Self::of`], erring on a step no shader takes.
    fn of_taken(computed: &CodeEncoding, value_type: ValueType) -> Result<Self> {
        Self::of(computed, value_type)?.ok_or_else(|| {
            unsupported_error!(
                "reading a function computing a {} as one computing a {}, which no shader does by itself",
                computed.value_type().label(),
                value_type.label()
            )
        })
    }

    fn encoding(&self) -> CodeEncoding {
        match self {
            ValueRead::AsComputed(encoding) => *encoding,
            ValueRead::Drawn(encoding, _) | ValueRead::Subtype(encoding, _) => (*encoding).into(),
        }
    }
}

/// How a shape's coverage, an opacity, is read as `value_type`, which `slots` draws a shape into
/// (`ValueTypeStep::Drawn`): white at that alpha as a colour ([`subtype_read_as_colour`]), else the
/// same number in `value_type`'s encoding - an opacity reaching it by a subtype kept, a relabel or
/// a number read as a length, all of a float.
fn coverage_read_as(value_type: ValueType) -> Result<(Encoding, WgslOf)> {
    let as_colour =
        (ValueType::Opacity.subtype_reading(value_type)).and_then(subtype_read_as_colour);
    if let Some(as_colour) = as_colour {
        return Ok(as_colour);
    }
    let encoding = Encoding::of_shader_value(value_type).with_internal_context(|| {
        format!(
            "a shape drawn as a {}, which no shader holds",
            value_type.label()
        )
    })?;
    Ok((encoding, str::to_owned))
}

/// The encoding a ValueFunction computing `computed` gives once read as a `value_type`
/// ([`ValueRead::of`]), which is then converted to the encoding it is read in.
pub(crate) fn encoding_read_as(
    computed: &CodeEncoding,
    value_type: ValueType,
) -> Result<CodeEncoding> {
    Ok(ValueRead::of_taken(computed, value_type)?.encoding())
}

/// Whether a ValueFunction computing `computed` is read as a `value_type` by the shader reading it
/// ([`ValueRead::of`]).
pub(crate) fn is_read_as(computed: &CodeEncoding, value_type: ValueType) -> Result<bool> {
    Ok(ValueRead::of(computed, value_type)?.is_some())
}

/// `called`, computing `computed`, read as a value of `read`'s ValueType ([`ValueRead::of`]): the
/// part reading it so - itself, a shape drawn antialiased over one pixel, an opacity as white at
/// that alpha, or a level as a grey - and the encoding it gives.
fn read_as_value_type(
    composer: &mut WgslComposer,
    called: PartFunction,
    computed: CodeEncoding,
    read: &ValueFunctionType,
) -> Result<(PartFunction, CodeEncoding)> {
    let value_read = ValueRead::of_taken(&computed, read.encoding.value_type())?;
    let arguments = read.wgsl_argument_list()?;
    let (imports, expression) = match value_read {
        ValueRead::AsComputed(encoding) => return Ok((called, encoding)),
        // Inside where the distance is negative, its edge softened over the footprint: a true
        // distance moves by as much over it (`builtin::antialias`, composing anywhere).
        ValueRead::Drawn(_, wgsl) => (
            "import builtin::antialias::antialiased_step;",
            wgsl(&format!("antialiased_step(0.0, -computed({arguments}))")),
        ),
        ValueRead::Subtype(_, wgsl) => ("", wgsl(&format!("computed({arguments})"))),
    };
    let encoding = value_read.encoding();
    let wgsl = ValueFunctionType {
        encoding,
        form: read.form.clone(),
    }
    .wgsl_function_returning("read_as", &expression)?;
    let read_as = composer
        .add_part(
            &format!("{imports}\n{wgsl}"),
            &[("computed".to_owned(), called.into())],
            &CodeEnvironment::none(),
        )?
        .function("read_as")?;
    Ok((read_as, encoding))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu_helpers::conversions_wgsl;
    use crate::test_utils::run_on_the_gpu;

    /// A colour of a known encoding, read in a space known only at runtime, is converted by the
    /// flags of that space into what the conversion written for it gives, for each space.
    #[test]
    fn a_colour_converted_by_flags_is_as_converted_for_its_space() {
        let read = CodeEncoding::ColorSpaceAtRuntime {
            alpha: AlphaEncoding::Premultiplied,
        };
        let from = Encoding::color(slots::ColorSpace::Oklab, AlphaEncoding::Premultiplied);
        // An orange in Oklab, premultiplied at 0.8.
        let colour = "vec4f(0.6, 0.08, 0.1, 0.8)";
        let by_flags = flags_switch_wgsl(
            &CodeEncoding::Fixed(from),
            &read,
            None,
            Some("space"),
            "computed()",
        )
        .unwrap();
        let mut declarations = format!(
            "{}\n{}\nfn computed() -> vec4f {{ return {colour}; }}\nfn by_flags(space: u32) -> vec4f {{\n    {by_flags}\n}}\n",
            conversions_wgsl(),
            converted_by_flags_wgsl(),
        );
        let possible = read.possible_encodings();
        let mut body = String::new();
        for (index, to) in possible.iter().enumerate() {
            let fixed = (EncodingConversion::between(&from, to).unwrap())
                .wgsl("computed()")
                .unwrap();
            declarations += &format!("fn fixed_{index}() -> vec4f {{ return {fixed}; }}\n");
            // Called once per component: WARP read garbage for `by_flags(0u)[1]` when the flags
            // were an array indexed by the space.
            for component in 0..4 {
                let (by_flags, fixed) = (index * 8 + component, index * 8 + 4 + component);
                body += &format!(
                    "    results[{by_flags}] = bitcast<u32>(by_flags({index}u)[{component}]);\n"
                );
                body += &format!(
                    "    results[{fixed}] = bitcast<u32>(fixed_{index}()[{component}]);\n"
                );
            }
        }
        let words = run_on_the_gpu(&declarations, &[], &body, possible.len() * 8);
        let floats: Vec<f32> = words.iter().map(|word| f32::from_bits(*word)).collect();
        for (to, both) in possible.iter().zip(floats.chunks(8)) {
            let (by_flags, fixed) = both.split_at(4);
            for (by_flags, fixed) in by_flags.iter().zip(fixed) {
                // Relative past 1: a hue is in degrees, up to 360.
                assert!(
                    (by_flags - fixed).abs() <= 1e-4 * fixed.abs().max(1.),
                    "{to:?}: {by_flags:?} by flags, {fixed:?} written for it"
                );
            }
        }
        // Each space gives its own numbers: the flags were not all one.
        let first_red = floats[0];
        assert!(
            (floats.chunks(8).skip(1)).any(|both| (both[0] - first_red).abs() > 1e-3),
            "{floats:?}"
        );
    }
}
