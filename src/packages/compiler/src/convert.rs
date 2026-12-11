//! Inserting a conversion HirNode when the target type is only known at
//! runtime: the ValueType a uniform field stores, the type of the input a subtype
//! or a wire feeds. Spelled directly when the type is known at compile time,
//! `HirConvertTo::<DtyX>::new_from`. Conversions are always explicit
//! HirNodes: a `connect` accepting a subtype only lets `insert_conversions`
//! add one. See `120-Convert Redesign.md`.

use crate::hir_graph::GraphBuilder;
use crate::ir::{
    CONVERTED_INPUT, HirConstant, HirConvertDyn, HirConvertImage, HirValueFunction,
    ValueFunctionType,
};
use crate::pin::image_data_leaf_type;
use crate::pin::{InputPinGroup, IntoOutputPin, OutputPin, PinType, TypedAtConstruction};
use runtime::operations::prelude::*;
use slots::prelude::ImageStorageValue;
use slots::{
    AlphaEncoding, CodeEncoding, Encoding, Form, LeafType, RadianceToColor, RadianceUnit,
    ResolvedConversion, SlotType, Stored, ValueType, ValueTypeStep,
};
use utils::{Result, ResultExt, internal_error, unsupported_error};

/// Inserts what converts `producer` into a pin of `to` as `conversion` says, by what each is: a
/// ValueFunction into the function its reader calls, composed into that reader's shader
/// ([`convert_function_with`]), or into the function of what a pin of stored data stores, which
/// it bakes; ImageData read by code as a function sampling it, where a ValueType step reads its
/// values as another ValueType; any other image per pixel, stored as `image_storage` gives for
/// it ([`convert_image_with`]); else a value ([`convert_with`]). A shape drawn is left to what
/// reads it, which draws it: its reader's code, or the bake of a pin of stored data.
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
        // ImageData read by code, as a function sampling it, converted as code where a ValueType
        // step reads its values as another ValueType's: no op converts one ValueType's texels
        // into another's - but `Radiance` shown as a `Color`, which its per-pixel conversion
        // tonemaps or clamps.
        // TODO(Compiler) every conversion of ImageData realized so (11b11's item 2).
        (PinType::Data(ref data), PinType::ValueFunction(function))
            if conversion.value.value_type_step.is_some()
                && conversion.radiance_to_color().is_none()
                && let Some(leaf) = image_data_leaf_type(data) =>
        {
            let read = image_read_as_function(leaf)?;
            // Read as it is, its reader drawing it.
            let (to, conversion) = if drawn {
                (read.clone(), ResolvedConversion::default())
            } else {
                (function.clone(), conversion)
            };
            let mut converting = HirValueFunction::converting(read, to, &conversion)?;
            converting.input_pin(CONVERTED_INPUT)?.connect(producer)?;
            graph.add_fallible_dyn_node(converting)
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
            Some(SlotType::Leaf(leaf)) if leaf.is_function_of_a_position_2d() => {
                let stored = image_storage(&leaf)?;
                convert_image_with(graph, producer, conversion, leaf, stored)
            }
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

/// Inserts a `HirConvertImage` converting the image `producer` per pixel as
/// `conversion` says - what [`convert_with`] does for a value - into an
/// image of `to` stored as `target`, narrowed into [0, 1] where it shows
/// `Radiance` as a `Color` (`target_showing`).
pub fn convert_image_with(
    graph: &mut impl GraphBuilder,
    producer: impl IntoOutputPin,
    conversion: ResolvedConversion,
    to: LeafType,
    target: Stored,
) -> Result<OutputPin<TypedAtConstruction>> {
    let target = target.converted_to(target_showing(
        target.encoding(),
        conversion.radiance_to_color(),
    ))?;
    let target = graph.add_node(HirConstant::new(ImageStorageValue(target)));
    let mut converted = HirConvertImage::with_conversion(conversion, to);
    converted.image.connect(producer.into_output_pin())?;
    converted.target.connect(target);
    Ok(graph.add_dyn_node(converted))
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
