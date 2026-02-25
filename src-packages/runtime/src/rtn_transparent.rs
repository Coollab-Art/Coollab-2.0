use crate::prelude::*;

#[derive(Debug)]
pub struct RtnTransparent;

impl RuntimeNode for RtnTransparent {
    #[instrument(skip(_ctx))]
    fn execute(&self, _ctx: &mut ExecutionContext) -> RuntimeData {
        RuntimeData::CpuImage(CpuImage(Arc::new(image::DynamicImage::ImageRgba8(
            image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 0])),
        ))))
    }

    fn kind(&self) -> NodeKind {
        NodeKind::Cpu
    }
}
