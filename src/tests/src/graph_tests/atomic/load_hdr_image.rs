//! An HDR file holds linear light: shown, it is encoded to sRGB on the way out,
//! so its midtones read as the photo shows them rather than too dark. Its
//! light is clipped into the display's range rather than tonemapped, as a
//! wire's Clamp reading shows it: `conversion/tonemapped_hdr_image` shows
//! the same light tonemapped, the root's default.

use crate::Result;
use compiler::data_graph::*;
use compiler::image::DtnLoadImage;
use compiler::ir::*;
use runtime::operations::prelude::{
    FilePixels, InterpolationFilter, ResizeBehaviour, ResizePlacement,
};
use slots::prelude::*;
use slots::{Encoding, KindStep, RadianceToColor, SimpleType, WireReading};
use std::path::Path;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let load_image =
        {
            let mut load_image = DtnLoadImage::new();
            load_image.pixels = FilePixels::Radiance;
            load_image.path.connect(
                graph.add_node(DtnConstant::new(PathValue::new(
                    Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("src/model_tests/spruit_sunrise_1k_HDR.hdr"),
                ))),
            );
            graph.add_node(load_image)
        };
    // Fitted to the render size here, filtering the light before it is
    // clipped, as the root's fit would.
    let clipped = {
        let size = graph.render_size();
        let mut clipped = DtnConvertImage::fitted(
            size,
            ResizeBehaviour {
                placement: ResizePlacement::Fit,
                filter: InterpolationFilter::Linear,
            },
        );
        clipped.image.connect(load_image)?;
        clipped
            .target
            .connect(graph.add_node(DtnConstant::new(ImageEncodingValue(
                Encoding::SRGB_U8_STRAIGHT,
            ))));
        clipped.reading.kind = Some(KindStep::Reading(WireReading::RadianceToColor(
            RadianceToColor::Clamp,
        )));
        clipped.output_type = SimpleType::COLOR_IMAGE;
        graph.add_node(clipped)
    };

    graph.set_output(clipped);
    Ok(Box::new(graph))
}
