use crate::prelude::*;

#[derive(Debug, Clone)]
pub struct OpLoadImageFromMemoryDesc {
    pub label: Option<String>,
    pub data: Arc<Vec<u8>>,
}

impl OpLoadImageFromMemoryDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![]
    }
}

#[derive(Debug)]
pub struct OpLoadImageFromMemory {
    desc: OpLoadImageFromMemoryDesc,
    cached: Option<ImageData>,
}

impl OpLoadImageFromMemory {
    pub fn new(desc: &OpLoadImageFromMemoryDesc) -> Self {
        Self {
            desc: desc.clone(),
            cached: None,
        }
    }
}

impl Operation for OpLoadImageFromMemory {
    fn label(&self) -> &str {
        self.desc.label.as_deref().unwrap_or("LoadImageFromMemory")
    }

    #[instrument(skip(_ctx))]
    fn execute(&mut self, _ctx: &mut GpuContext) -> Result<Vec<Data>> {
        if let Some(cached) = &self.cached {
            return Ok(vec![Data::Image(cached.clone())]);
        }

        let image = match image::load_from_memory(&self.desc.data) {
            Ok(img) => img,
            Err(e) => {
                // If the format is unsupported, gracefully fallback to a transparent 1x1 image
                eprintln!("Failed to decode embedded image, using fallback: {}", e);
                image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
                    1,
                    1,
                    image::Rgba([0, 0, 0, 0]),
                ))
            }
        };
        let cpu_image = CpuImage(Arc::new(image));
        let image_data = ImageData::from_cpu(cpu_image, ColorSpace::Srgb);

        self.cached = Some(image_data.clone());
        Ok(vec![Data::Image(image_data)])
    }

    fn preload(&mut self, _ctx: &mut PreloadContext) {
        if self.cached.is_some() {
            return;
        }
        let image = match image::load_from_memory(&self.desc.data) {
            Ok(img) => img,
            Err(e) => {
                eprintln!(
                    "Failed to decode embedded image during preload, using fallback: {}",
                    e
                );
                image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
                    1,
                    1,
                    image::Rgba([0, 0, 0, 0]),
                ))
            }
        };
        let cpu_image = CpuImage(Arc::new(image));
        self.cached = Some(ImageData::from_cpu(cpu_image, ColorSpace::Srgb));
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, _ctx: &ResolveContext) -> Result<OpVersion> {
        Ok(OpVersion::NeverChanges)
    }
}
