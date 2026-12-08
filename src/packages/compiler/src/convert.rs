//! Inserting a conversion HirNode when the target type is only known at
//! runtime: the ValueType a uniform field stores, the type of the input a subtype
//! or a wire feeds. Spelled directly when the type is known at compile time,
//! `HirConvertTo::<DtyX>::new_from`. Conversions are always explicit
//! HirNodes: a `connect` accepting a subtype only lets `insert_conversions`
//! add one. See `120-Convert Redesign.md`.

use crate::hir_graph::GraphBuilder;
use crate::ir::{
    CONVERTED_INPUT, HirConstant, HirConvertImage, HirConvertTo, HirValueFunction,
    ValueFunctionType,
};
use crate::pin::{InputPinGroup, IntoOutputPin, OutputPin, PinType, TypedAtConstruction};
use runtime::operations::prelude::*;
use slots::prelude::ImageStorageValue;
use slots::{Encoding, Form, LeafType, RadianceToColor, ResolvedConversion, SlotType, Stored};
use utils::{Result, ResultExt, internal_error, unsupported_error};

/// Inserts what converts `producer` into a pin of `to` as `conversion` says, by what each is: a
/// ValueFunction into the function its reader calls, composed into that reader's shader
/// ([`convert_function_with`]); an image per pixel, stored as `image_storage` gives for it
/// ([`convert_image_with`]); else a value ([`convert_with`]). An unsupported error converting
/// a ValueFunction into stored data, which is baked only once converted.
pub fn convert(
    graph: &mut impl GraphBuilder,
    producer: impl IntoOutputPin,
    to: &PinType,
    conversion: ResolvedConversion,
    image_storage: impl FnOnce(&LeafType) -> Result<Stored>,
) -> Result<OutputPin<TypedAtConstruction>> {
    let producer = producer.into_output_pin();
    match (producer.pin_type(), to) {
        (PinType::ValueFunction(_), PinType::ValueFunction(function)) => {
            convert_function_with(graph, producer, function.clone(), &conversion)
        }
        (PinType::ValueFunction(from), PinType::Data(data)) => Err(unsupported_error!(
            "converting what a function computes, a {}, where it is stored as a {data}",
            from.leaf_type().value_type().label()
        )),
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

/// Inserts a `HirConvertTo` converting `producer` to `to` the one way the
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

macro_rules! define_convert_with {
    ($($variant:ident => $value:ty;)*) => {
        /// Inserts a `HirConvertTo` converting `producer` to `to` as
        /// `conversion` says, for a target type only known at runtime (e.g.
        /// a reflected UBO field) - reifies the `DataType` into the
        /// statically-typed HirNode. Errs on a non-value target (there is no
        /// conversion *to* an `Image`, a `Shader`, ...).
        pub fn convert_with(
            graph: &mut impl GraphBuilder,
            producer: impl IntoOutputPin,
            to: DataType,
            conversion: ResolvedConversion,
        ) -> Result<OutputPin<TypedAtConstruction>> {
            let producer = producer.into_output_pin();
            let from = (producer.pin_type().into_data_type())
                .with_context(|| format!("converting it to a {to}"))?;
            $(
                if to == pastey::paste! { DataType::[<$variant:snake:upper>] } {
                    let mut convert = pastey::paste! { HirConvertTo::<[<Dty $variant>]>::new_from(from) };
                    convert.conversion = conversion;
                    convert.input.connect(producer)?;
                    return Ok(graph.add_node(convert).into_output_pin());
                }
            )*
            Err(internal_error!("cannot convert a value to {to:?}"))
        }
    };
}
slots::for_each_value_variant!(define_convert_with);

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

    /// `convert_implicitly` reifies a runtime `DataType` into the
    /// statically-typed `HirConvertTo` node - same graph shape as spelling
    /// the type at compile time.
    #[test]
    fn convert_implicitly_reifies_the_runtime_data_type() {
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
