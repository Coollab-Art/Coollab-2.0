//! Where a unit's uniform fields take a value of another kind than they
//! store: a shader has no type for a date or an enum, so a `vec4` or an
//! `int` stores it (`UboField::value_kind`).

use crate::convert::convert_to;
use crate::ir::{IrGraph, IrNode};
use crate::pin::{OutputPin, OutputPinAddress, TypedAtConstruction};
use crate::uniform_field::authoring_data_type_of;
use runtime::operations::prelude::DataType;
use std::collections::HashMap;
use utils::{OptionExt, Result, internal_error};

/// Feeds each uniform field taking another kind than it stores through a
/// conversion to the kind it stores, one per producer and kind, shared by
/// every field needing it. The uniform write then only narrows a value to
/// its field's width.
// TODO(Compiler) an op-fusion pass would fold each conversion into the
// uniform write it feeds (`Op Fusion.md`).
pub(crate) fn convert_uniform_fields(graph: &mut IrGraph) -> Result<()> {
    let mut to_convert = Vec::new();
    for (buffer, node) in graph.nodes.iter().enumerate() {
        let IrNode::UniformBuffer(uniform_buffer) = node else {
            continue;
        };
        for (field, producer) in uniform_buffer.fields_to_convert() {
            // Codegen refuses the unplugged pin.
            let Some(producer) = producer else {
                continue;
            };
            let stored = uniform_buffer
                .layout
                .fields
                .get(field)
                .internal_context("a uniform field out of its buffer")?
                .encoding;
            to_convert.push((buffer, field, producer, authoring_data_type_of(stored)));
        }
    }
    let mut conversions: HashMap<(OutputPinAddress, DataType), OutputPin<TypedAtConstruction>> =
        HashMap::new();
    for (buffer, field, producer, target) in to_convert {
        let key = (producer.address, target.clone());
        let converted = match conversions.get(&key) {
            Some(converted) => converted.clone(),
            None => {
                let converted = convert_to(graph, producer, target)?;
                conversions.insert(key, converted.clone());
                converted
            }
        };
        let Some(IrNode::UniformBuffer(uniform_buffer)) = graph.nodes.get_mut(buffer) else {
            return Err(internal_error!(
                "a uniform buffer moved while its fields were converted"
            ));
        };
        uniform_buffer.feed_converted(field, converted)?;
    }
    Ok(())
}
