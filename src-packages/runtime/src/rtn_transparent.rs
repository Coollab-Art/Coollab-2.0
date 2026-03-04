use crate::prelude::*;

#[derive(Debug)]
pub struct RtnTransparent {
    label: String,
}

impl RtnTransparent {
    pub fn new(desc: &RtnTransparentDesc) -> Self {
        let default = "Transparent";
        Self {
            label: match &desc.label {
                Some(desc_label) => format!("{default} {desc_label}"),
                None => default.to_owned(),
            },
        }
    }
}

impl RuntimeNode for RtnTransparent {
    fn label(&self) -> &str {
        &self.label
    }

    #[instrument(skip(_ctx))]
    fn execute(&mut self, _ctx: &mut ExecutionContext) -> Result<RuntimeData> {
        Ok(RuntimeData::Image(ImageData::from_cpu(
            CpuImage(Arc::new(image::DynamicImage::ImageRgba8(
                image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 0])),
            ))),
            DataOwnership::WontChange,
        )))
    }

    fn kind(&self) -> NodeKind {
        NodeKind::Cpu
    }

    fn version(&self, _ctx: &VersionContext) -> Result<NodeVersion> {
        Ok(NodeVersion::NeverChanges)
    }
}
