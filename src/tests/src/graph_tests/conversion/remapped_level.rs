//! A Percentage wired into a number, its wire remapping [0, 1] onto [0.2, 1],
//! drives a grey: 0.25 lands on 0.4, a mid grey (sRGB 170), where read as is
//! it would be 0.25 (sRGB 137). The number is read as a grey of that much
//! linear light, a subtype the compiler converts on its own.

use crate::Result;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::pin::IntoOutputPin;
use runtime::operations::prelude::*;
use slots::prelude::*;
use slots::{Plug, PlugEnd, PlugTo, SlotType, ValueRange, ValueType, plug};

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();

    let level = graph.add_node(HirConstant::new(PercentageValue(0.25)));
    let remapped = {
        let (percentage, number) = (
            SlotType::single(ValueType::Percentage),
            SlotType::single(ValueType::Number),
        );
        let Plug::Allowed(offer) = plug(PlugEnd::new(&percentage), PlugTo::new(&number)) else {
            panic!("a Percentage plugs into a number");
        };
        let onto = (offer.choice_on_plugging(Some(ValueRange::new(0.2, 1.))))
            .expect("a Percentage read as a number is remapped onto a range with both ends");
        let mut remapped = HirConvertTo::<DtyNumber>::new_from(DataType::PERCENTAGE);
        remapped.conversion = offer.resolved(&onto)?;
        remapped.input.connect(level)?;
        graph.add_node(remapped)
    };
    let grey = {
        let mut grey = HirFlatColorImage::new();
        grey.color.connect(remapped.into_output_pin())?;
        grey.size.connect(graph.render_size());
        graph.add_node(grey)
    };
    graph.set_output(grey);
    Ok(Box::new(graph))
}
