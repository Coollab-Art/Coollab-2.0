//! An HDR photo, `Radiance`, wired into an input reading `Color`s, its wire
//! tonemapping it (ACES fitted), per pixel: beside `atomic/load_hdr_image`, which shows
//! the same light clipped, the bright sky keeps its gradient instead of
//! burning out to white, and the midtones are darker and more contrasted.

use crate::Result;
use compiler::hir_graph::*;
use compiler::image::HirLoadImage;
use compiler::ir::*;
use runtime::operations::prelude::FilePixels;
use slots::prelude::*;
use slots::{LeafType, RadianceToColor, Stored};
use std::path::Path;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();

    let photo =
        {
            let mut photo = HirLoadImage::new();
            photo.pixels = FilePixels::Radiance;
            photo.path.connect(
                graph.add_node(HirConstant::new(PathValue::new(
                    Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("src/model_tests/spruit_sunrise_1k_HDR.hdr"),
                ))),
            );
            graph.add_node(photo)
        };
    let tonemapped = {
        let mut tonemapped = HirConvertImage::new();
        tonemapped.image.connect(photo)?;
        tonemapped
            .target
            .connect(graph.add_node(HirConstant::new(ImageStorageValue(
                Stored::SRGB_U8_STRAIGHT,
            ))));
        tonemapped.losses.radiance = Some(RadianceToColor::Tonemap);
        tonemapped.output_type = LeafType::COLOR_OF_A_POSITION_2D;
        graph.add_node(tonemapped)
    };
    graph.set_output(tonemapped);
    Ok(Box::new(graph))
}
