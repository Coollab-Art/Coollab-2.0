use crate::operations::prelude::TextureSampling;
use crate::prelude::*;

#[derive(Debug, Default)]
pub struct SamplerCache {
    samplers: HashMap<TextureSampling, Arc<wgpu::Sampler>>,
}

impl SamplerCache {
    pub fn get_or_create(
        &mut self,
        device: &wgpu::Device,
        sampling: TextureSampling,
    ) -> Arc<wgpu::Sampler> {
        self.samplers
            .entry(sampling)
            .or_insert_with(|| Arc::new(device.create_sampler(&sampling.to_sampler_descriptor())))
            .clone()
    }
}
