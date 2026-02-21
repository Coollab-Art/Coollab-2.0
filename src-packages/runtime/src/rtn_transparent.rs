use crate::prelude::*;

#[derive(Debug)]
pub struct RtnTransparent;

impl RuntimeNode for RtnTransparent {
    #[instrument]
    fn execute(&self, _ctx: &RuntimeContextHandle, _render_size: ImageSize) -> RuntimeData {
        RuntimeData::CpuImage(CpuImage(Arc::new(image::DynamicImage::ImageRgba8(
            image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 0])),
        ))))
    }
}
