use crate::operations::wgpu;
use runtime_derive::EnumDataType;
use values::EnumValueBridge;

/// How a shader samples a texture bound to it. Distinct from `InterpolationFilter`,
/// which picks the filter of an image-resize operation: this one also decides
/// whether the mip chain is read, which is a property of how the binding is used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, EnumValueBridge, EnumDataType)]
pub enum TextureSampling {
    Nearest,
    /// Bilinear within mip level 0 only, never reading the mip chain. What ISF
    /// shaders get: the reference implementation (VVISF) creates textures with
    /// plain `GL_LINEAR` and no mipmaps, so a shader's LOD bias is a no-op there.
    /// See `132-Texture Sampling and VVISF Parity.md`.
    Bilinear,
    /// Bilinear within a level plus blending between levels, so minified samples
    /// are prefiltered instead of aliasing. For 3D geometry, where a fragment can
    /// cover many texels. See `24-Mipmap Generation and LOD Bias.md`.
    Trilinear,
}

impl TextureSampling {
    pub fn to_sampler_descriptor(self) -> wgpu::SamplerDescriptor<'static> {
        let filter = match self {
            TextureSampling::Nearest => wgpu::FilterMode::Nearest,
            TextureSampling::Bilinear | TextureSampling::Trilinear => wgpu::FilterMode::Linear,
        };
        wgpu::SamplerDescriptor {
            // TODO(GPU) address mode should become configurable per texture binding
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: filter,
            min_filter: filter,
            mipmap_filter: match self {
                TextureSampling::Nearest | TextureSampling::Bilinear => {
                    wgpu::MipmapFilterMode::Nearest
                }
                TextureSampling::Trilinear => wgpu::MipmapFilterMode::Linear,
            },
            // Pinning the LOD to 0 is what makes `Nearest`/`Bilinear` ignore the mip
            // chain: the textures still have mipmaps (the blit path reads them).
            lod_max_clamp: match self {
                TextureSampling::Nearest | TextureSampling::Bilinear => 0.0,
                TextureSampling::Trilinear => 32.0, // wgpu's default, i.e. every level
            },
            anisotropy_clamp: match self {
                TextureSampling::Nearest | TextureSampling::Bilinear => 1,
                TextureSampling::Trilinear => 16,
            },
            ..Default::default()
        }
    }
}
