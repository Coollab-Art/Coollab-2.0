//! A Normalized wired into a number, its wire remapping [0, 1] onto [0.2, 1],
//! drives a grey: 0.25 lands on 0.4, a mid grey (sRGB 170), where read as is
//! it would be 0.25 (sRGB 137). The number is read as a grey of that much
//! linear light, a subtype the compiler converts on its own.

use crate::Result;
use compiler::data_graph::*;
use compiler::ir::*;
use compiler::pin::IntoOutputPin;
use runtime::operations::prelude::*;
use slots::prelude::*;
use slots::{NormalizedToNumber, ResolvedConversion, ValueRange, WireReading};

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let level = graph.add_node(DtnConstant::new(NormalizedValue(0.25)));
    let remapped = {
        let mut remapped = DtnConvertTo::<DtyNumber>::new_from(DataType::NORMALIZED);
        remapped.conversion = ResolvedConversion::of_reading(WireReading::NormalizedToNumber(
            NormalizedToNumber::Remap(ValueRange::new(0.2, 1.)),
        ));
        remapped.input.connect(level)?;
        graph.add_node(remapped)
    };
    let grey = {
        let mut grey = DtnFlatColorImage::new();
        grey.color.connect(remapped.into_output_pin())?;
        grey.size.connect(graph.render_size());
        graph.add_node(grey)
    };
    graph.set_output(grey);
    Ok(Box::new(graph))
}
