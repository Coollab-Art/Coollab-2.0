use crate::prelude::*;

#[derive(Debug)]
pub struct RtnTransparent;

impl RuntimeNode for RtnTransparent {
    #[instrument(skip(_ctx))]
    fn execute(&mut self, _ctx: &mut ExecutionContext) -> RuntimeData {
        RuntimeData::Image(ImageData::from_cpu(
            CpuImage(Arc::new(image::DynamicImage::ImageRgba8(
                image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 0])),
            ))),
            DataOwnership::WontChange,
        ))
    }

    fn kind(&self) -> NodeKind {
        NodeKind::Cpu
    }

    fn version(&self, _ctx: &VersionContext) -> Result<NodeVersion> {
        Ok(NodeVersion::NeverChanges)
    }
}
