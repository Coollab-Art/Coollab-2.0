use crate::prelude::*;

#[derive(Debug, Default)]
pub struct SamplerCache {
    samplers: HashMap<wgpu::FilterMode, Arc<wgpu::Sampler>>,
}

impl SamplerCache {
    pub fn get_or_create(
        &mut self,
        device: &wgpu::Device,
        filter: wgpu::FilterMode,
    ) -> Arc<wgpu::Sampler> {
        self.samplers
            .entry(filter)
            .or_insert_with(|| {
                Arc::new(device.create_sampler(&wgpu::SamplerDescriptor {
                    // TODO(GPU) address mode should become configurable per texture binding
                    address_mode_u: wgpu::AddressMode::ClampToEdge,
                    address_mode_v: wgpu::AddressMode::ClampToEdge,
                    address_mode_w: wgpu::AddressMode::ClampToEdge,
                    mag_filter: filter,
                    min_filter: filter,
                    mipmap_filter: match filter {
                        wgpu::FilterMode::Nearest => wgpu::MipmapFilterMode::Nearest,
                        wgpu::FilterMode::Linear => wgpu::MipmapFilterMode::Linear,
                    },
                    anisotropy_clamp: if filter == wgpu::FilterMode::Nearest {
                        1
                    } else {
                        16
                    },
                    ..Default::default()
                }))
            })
            .clone()
    }
}
