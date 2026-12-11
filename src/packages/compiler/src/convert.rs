//! Inserting a conversion HirNode when the target type is only known at
//! runtime: the ValueType a uniform field stores, the type of the input a subtype
//! or a wire feeds. Spelled directly when the type is known at compile time,
//! `HirConvertTo::<DtyX>::new_from`. Conversions are always explicit
//! HirNodes: a `connect` accepting a subtype only lets `insert_conversions`
//! add one. See `120-Convert Redesign.md`.

use crate::gpu_helpers::HirBake;
use crate::hir_graph::GraphBuilder;
use crate::ir::{
    CONVERTED_INPUT, HirConvertDyn, HirImageSize, HirReadImageSpan, HirValueFunction,
    ValueFunctionType,
};
use crate::pin::image_data_leaf_type;
use crate::pin::{InputPinGroup, IntoOutputPin, OutputPin, PinType, TypedAtConstruction};
use runtime::operations::prelude::*;
use slots::{
    AlphaEncoding, CodeEncoding, Encoding, Form, LeafType, RadianceToColor, RadianceUnit,
    ResolvedConversion, SlotType, StorageFormats, Stored, ValueType, ValueTypeStep,
};
use utils::{Result, ResultExt, internal_error, unsupported_error};

/// Inserts what converts `producer` into a pin of `to` as `conversion` says, by what each is: a
/// ValueFunction into the function its reader calls, composed into that reader's shader
/// ([`convert_function_with`]), or into the function of what a pin of stored data stores, which
/// it bakes; ImageData read as a function sampling it, converted as code, and baked at its own
/// texels where the pin stores data, as `image_storage` gives for it; else a value
/// ([`convert_with`]). A shape drawn is left to what reads it, which draws it: its reader's code,
/// or the bake of a pin of stored data.
pub fn convert(
    graph: &mut impl GraphBuilder,
    producer: impl IntoOutputPin,
    to: &PinType,
    conversion: ResolvedConversion,
    image_storage: impl FnOnce(&LeafType) -> Result<Stored>,
) -> Result<OutputPin<TypedAtConstruction>> {
    let producer = producer.into_output_pin();
    let drawn = conversion.value.value_type_step == Some(ValueTypeStep::Drawn);
    match (producer.pin_type(), to) {
        (PinType::ValueFunction(_), _) if drawn => Ok(producer),
        (PinType::ValueFunction(_), PinType::ValueFunction(function)) => {
            convert_function_with(graph, producer, function.clone(), &conversion)
        }
        // Converted as code into a function of what the pin stores, which it bakes.
        (PinType::ValueFunction(from), PinType::Data(data)) => {
            let Some(SlotType::Leaf(leaf)) = data.as_slot() else {
                return Err(unsupported_error!(
                    "converting what a function computes, a {}, where it is stored as a {data}",
                    from.leaf_type().value_type().label()
                ));
            };
            let stored = image_storage(leaf)?;
            let leaf = CodeEncoding::from(stored.encoding()).leaf_type(leaf.form().clone());
            let function = ValueFunctionType::of_code(&leaf, stored.encoding())?;
            convert_function_with(graph, producer, function, &conversion)
        }
        // ImageData converted is read as a function sampling it, converted as code.
        (PinType::Data(ref data), PinType::ValueFunction(function))
            if let Some(leaf) = image_data_leaf_type(data) =>
        {
            image_converted_as_code(graph, producer, leaf, function.clone(), &conversion)
        }
        // Converted as code into a function of what the pin stores, baked at the ImageData's own
        // resolution over its own span: each texel of the bake is one of the ImageData's, never
        // resampled.
        (PinType::Data(ref data), PinType::Data(target))
            if let Some(leaf) = image_data_leaf_type(data)
                && let Some(target_leaf) = image_data_leaf_type(target) =>
        {
            let stored = image_storage(target_leaf)?;
            let stored = stored.converted_to(target_showing(
                stored.encoding(),
                conversion.radiance_to_color(),
            ))?;
            let code_leaf =
                CodeEncoding::from(stored.encoding()).leaf_type(target_leaf.form().clone());
            let function = ValueFunctionType::of_code(&code_leaf, stored.encoding())?;
            let converted =
                image_converted_as_code(graph, producer.clone(), leaf, function, &conversion)?;
            bake_at_the_texels_of(graph, converted, producer, target, stored)
        }
        // A single value wired into a function is a constant function of it: converted as a value.
        (PinType::Data(data), PinType::ValueFunction(function))
            if data
                .as_slot()
                .and_then(SlotType::as_leaf)
                .map(LeafType::form)
                == Some(&Form::Value) =>
        {
            let value = SlotType::Leaf(function.leaf_type().in_form(Form::Value));
            convert_with(graph, producer, DataType::Slot(value), conversion)
        }
        (PinType::Data(_), to) => match to.slot_type() {
            Some(slot_type) => convert_with(graph, producer, DataType::Slot(slot_type), conversion),
            None => Err(internal_error!("converting a value into a {to}")),
        },
    }
}

/// Inserts a `HirConvertDyn` converting `producer` to `to` the one way the
/// compiler converts by itself - a subtype's, or into the ValueType a shader
/// stores it as.
pub fn convert_implicitly(
    graph: &mut impl GraphBuilder,
    producer: impl IntoOutputPin,
    to: DataType,
) -> Result<OutputPin<TypedAtConstruction>> {
    let producer = producer.into_output_pin();
    let from = (producer.pin_type().into_data_type())
        .with_context(|| format!("converting it to a {to}"))?;
    let step = implicit_value_type_step(&from, &to);
    convert_with(
        graph,
        producer,
        to,
        ResolvedConversion::of_value_type_step(step),
    )
}

/// Inserts a `HirConvertDyn` converting `producer` to `to` as `conversion` says, for a target
/// type only known at runtime (e.g. a reflected UBO field, a colour without alpha a wire feeds).
/// Errs on a target that is no single value (there is no conversion *to* an `Image`, a
/// `Shader`, ...).
pub fn convert_with(
    graph: &mut impl GraphBuilder,
    producer: impl IntoOutputPin,
    to: DataType,
    conversion: ResolvedConversion,
) -> Result<OutputPin<TypedAtConstruction>> {
    let producer = producer.into_output_pin();
    let from = (producer.pin_type().into_data_type())
        .with_context(|| format!("converting it to a {to}"))?;
    if to.as_slot().and_then(SlotType::single_value_type).is_none() {
        return Err(internal_error!("cannot convert a value to {to:?}"));
    }
    let mut convert = HirConvertDyn::new_from(from, to);
    convert.conversion = conversion;
    convert.input.connect(producer)?;
    Ok(graph.add_dyn_node(convert))
}

/// Inserts a ValueFunction converting the ValueFunction `producer` into one of `to`, of the same
/// form, as `conversion` says - what [`convert_with`] does for data - composed into the shader of
/// what reads it (`HirValueFunction::converting`): no op ever holds a ValueFunction's values.
pub fn convert_function_with(
    graph: &mut impl GraphBuilder,
    producer: impl IntoOutputPin,
    to: ValueFunctionType,
    conversion: &ResolvedConversion,
) -> Result<OutputPin<TypedAtConstruction>> {
    let producer = producer.into_output_pin();
    let PinType::ValueFunction(from) = producer.pin_type() else {
        return Err(internal_error!(
            "converting a {} as a ValueFunction",
            producer.pin_type()
        ));
    };
    // A function of no argument stays one, which a pin calling one of arguments calls as a
    // constant function.
    let to = match from.form {
        Form::Value => ValueFunctionType {
            form: Form::Value,
            ..to
        },
        Form::Function { .. } | Form::List => to,
    };
    let mut converting = HirValueFunction::converting(from, to, conversion)?;
    converting.input_pin(CONVERTED_INPUT)?.connect(producer)?;
    graph.add_fallible_dyn_node(converting)
}

/// The function `to` computing what the ImageData `producer`, of `leaf`, holds, converted as
/// `conversion` says: read as a function sampling it, converted value by value
/// (`HirValueFunction::converting`). A shape drawn is read as it is, its reader drawing it.
fn image_converted_as_code(
    graph: &mut impl GraphBuilder,
    producer: OutputPin<TypedAtConstruction>,
    leaf: &LeafType,
    to: ValueFunctionType,
    conversion: &ResolvedConversion,
) -> Result<OutputPin<TypedAtConstruction>> {
    let read = image_read_as_function(leaf)?;
    let mut converting = if conversion.value.value_type_step == Some(ValueTypeStep::Drawn) {
        HirValueFunction::converting(read.clone(), read, &ResolvedConversion::default())?
    } else {
        HirValueFunction::converting(read, to, conversion)?
    };
    converting.input_pin(CONVERTED_INPUT)?.connect(producer)?;
    graph.add_fallible_dyn_node(converting)
}

/// The bake of `function` into ImageData of `target` stored as `stored`, at the resolution of the
/// ImageData `image` and over its span, so each of its texels is one of `image`'s.
fn bake_at_the_texels_of(
    graph: &mut impl GraphBuilder,
    function: OutputPin<TypedAtConstruction>,
    image: OutputPin<TypedAtConstruction>,
    target: &DataType,
    stored: Stored,
) -> Result<OutputPin<TypedAtConstruction>> {
    let PinType::ValueFunction(function_type) = function.pin_type() else {
        return Err(internal_error!("baking a {}", function.pin_type()));
    };
    let mut bake = HirBake::read_by(
        &function_type,
        target,
        Some(&StorageFormats::One(stored.format())),
    )?;
    bake.label = Some("an image converted".to_owned());
    bake.function.connect(function)?;
    bake.resolution
        .connect(graph.add_node(HirImageSize::new(image.clone())));
    let span = {
        let mut span = HirReadImageSpan::new();
        span.image.connect(image)?;
        graph.add_node_with_outputs(span)
    };
    bake.set_region(span.region);
    graph.add_fallible_dyn_node(bake)
}

/// The function ImageData of `leaf` is read as by the code converting it: in linear light for a
/// colour, premultiplied where it has alpha, else as a shader holds its ValueType. An unsupported
/// error for another ValueType.
fn image_read_as_function(leaf: &LeafType) -> Result<ValueFunctionType> {
    let alpha = if leaf.wrappers().with_alpha {
        AlphaEncoding::Premultiplied
    } else {
        AlphaEncoding::Opaque
    };
    let encoding = match leaf.value_type() {
        ValueType::Color => Encoding::linear_color(alpha),
        ValueType::Radiance => Encoding::Radiance {
            unit: RadianceUnit::Relative,
            alpha,
        },
        value_type => Encoding::of_shader_value(*value_type).ok_or_else(|| {
            unsupported_error!("reading an image of {} as a function", value_type.label())
        })?,
    };
    ValueFunctionType::of_code(leaf, encoding)
}

/// What an image converted into `target` is stored in: `target`, narrowed
/// into [0, 1] where it shows `Radiance` as a `Color` (`radiance_to_color`),
/// tonemapped or clamped, which yields no more.
pub(crate) fn target_showing(
    target: Encoding,
    radiance_to_color: Option<RadianceToColor>,
) -> Encoding {
    match radiance_to_color {
        Some(_) => target.narrowed_into_range(),
        None => target,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::HirConstant;
    use crate::ir::IrGraph;
    use slots::prelude::{ImageSizeValue, NumberValue};
    use utils::ImageSize;

    /// `convert_implicitly` converts into a `DataType` known only at runtime, its output of
    /// that type.
    #[test]
    fn convert_implicitly_converts_into_the_runtime_data_type() {
        let mut graph = IrGraph::new();
        let producer = graph
            .add_node(HirConstant::new(ImageSizeValue(ImageSize::ONE_PIXEL)))
            .into_output_pin();
        let converted =
            convert_implicitly(&mut graph, producer.clone(), DataType::VECTOR2).unwrap();
        assert_eq!(converted.pin_type(), DataType::VECTOR2.into());
        assert_ne!(converted.address, producer.address);
    }

    #[test]
    fn converting_to_a_non_value_type_errors() {
        let mut graph = IrGraph::new();
        let producer = graph
            .add_node(HirConstant::new(NumberValue(0.0)))
            .into_output_pin();
        assert!(convert_implicitly(&mut graph, producer, DataType::COLOR_IMAGE).is_err());
    }
}
