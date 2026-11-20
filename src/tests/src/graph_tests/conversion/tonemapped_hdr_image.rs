//! An HDR photo, light, wired into an input reading display colours, its wire
//! tonemapping it (ACES fitted), per pixel: beside `atomic/load_hdr_image`, which shows
//! the same light clipped, the bright sky keeps its gradient instead of
//! burning out to white, and the midtones are darker and more contrasted.

use crate::Result;
use compiler::data_graph::*;
use compiler::image::DtnLoadImage;
use compiler::ir::*;
use runtime::operations::prelude::FilePixels;
use slots::prelude::*;
use slots::{Encoding, KindStep, RadianceToColor, SimpleType, WireReading};
use std::path::Path;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let photo =
        {
            let mut photo = DtnLoadImage::new();
            photo.pixels = FilePixels::Radiance;
            photo.path.connect(
                graph.add_node(DtnConstant::new(PathValue::new(
                    Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("src/model_tests/spruit_sunrise_1k_HDR.hdr"),
                ))),
            );
            graph.add_node(photo)
        };
    let tonemapped = {
        let mut tonemapped = DtnConvertImage::new();
        tonemapped.image.connect(photo)?;
        tonemapped
            .target
            .connect(graph.add_node(DtnConstant::new(ImageEncodingValue(
                Encoding::SRGB_U8_STRAIGHT,
            ))));
        tonemapped.reading.kind = Some(KindStep::Reading(WireReading::RadianceToColor(
            RadianceToColor::Tonemap,
        )));
        tonemapped.output_type = SimpleType::COLOR_IMAGE;
        graph.add_node(tonemapped)
    };
    graph.set_output(tonemapped);
    Ok(Box::new(graph))
}
