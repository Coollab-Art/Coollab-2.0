use crate::prelude::*;
use runtime_derive::EnumDataType;
use values::EnumValueBridge;

/// How a sampler interpolates between texels within a mip level - the domain a
/// hardware sampler supports, which is why this is not the resize ops'
/// `InterpolationFilter` (that one's domain is whatever our blit shader
/// implements, and could grow variants no sampler can honour).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, EnumValueBridge, EnumDataType)]
pub enum SamplerFilter {
    Nearest,
    Linear,
}

impl SamplerFilter {
    pub fn to_wgpu(self) -> wgpu::FilterMode {
        match self {
            SamplerFilter::Nearest => wgpu::FilterMode::Nearest,
            SamplerFilter::Linear => wgpu::FilterMode::Linear,
        }
    }
}

/// Whether a minified sample reads the mip chain, and how it picks between
/// levels. One axis rather than raw `mipmap_filter` + `lod_max_clamp` fields:
/// those two can be combined into a contradiction (blend between levels while
/// only level 0 is reachable), whereas every variant here is a valid descriptor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, EnumValueBridge, EnumDataType)]
pub enum MipmapMode {
    /// Mip level 0 only. What ISF shaders get: the reference implementation
    /// (VVISF) never calls `glGenerateMipmap`, so a shader's LOD bias is a no-op
    /// there. Our textures still carry mip chains (the blit path reads them).
    /// See `132-Texture Sampling and VVISF Parity.md`.
    Off,
    /// Sample the single nearest level.
    Nearest,
    /// Blend between the two nearest levels, so minified samples are prefiltered
    /// instead of aliasing. For 3D geometry, where a fragment can cover many
    /// texels. See `24-Mipmap Generation and LOD Bias.md`.
    Linear,
}

impl MipmapMode {
    /// `mipmap_filter` plus the `lod_max_clamp` that makes it meaningful:
    /// pinning the LOD to 0 is what makes `Off` ignore the mip chain.
    fn to_wgpu(self) -> (wgpu::MipmapFilterMode, f32) {
        match self {
            MipmapMode::Off => (wgpu::MipmapFilterMode::Nearest, 0.0),
            // 32.0 is wgpu's default, i.e. every level.
            MipmapMode::Nearest => (wgpu::MipmapFilterMode::Nearest, 32.0),
            MipmapMode::Linear => (wgpu::MipmapFilterMode::Linear, 32.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, EnumValueBridge, EnumDataType)]
pub enum SamplerAddressMode {
    Clamp,
    Repeat,
    MirrorRepeat,
    // No `ClampToBorder` variant yet: it needs a border color we have no way to express yet.
}

impl SamplerAddressMode {
    pub fn to_wgpu(self) -> wgpu::AddressMode {
        match self {
            SamplerAddressMode::Clamp => wgpu::AddressMode::ClampToEdge,
            SamplerAddressMode::Repeat => wgpu::AddressMode::Repeat,
            SamplerAddressMode::MirrorRepeat => wgpu::AddressMode::MirrorRepeat,
        }
    }
}

/// One wrapping mode per texture axis, for callers that bake all three at once
/// rather than driving them from pins. Its `Default` is also what an unset
/// `OpSamplerDesc` axis resolves to, so the two can't drift.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SamplerAddressModes {
    pub u: SamplerAddressMode,
    pub v: SamplerAddressMode,
    pub w: SamplerAddressMode,
}

impl Default for SamplerAddressModes {
    fn default() -> Self {
        // Clamping is what a texture that isn't meant to tile wants.
        Self {
            u: SamplerAddressMode::Clamp,
            v: SamplerAddressMode::Clamp,
            w: SamplerAddressMode::Clamp,
        }
    }
}

#[derive(Debug, Clone)]
pub struct OpSamplerDesc {
    pub label: Option<String>,
    /// Filtering when a fragment covers less than one texel.
    pub magnification: InputPin<DtySamplerFilter>,
    /// Filtering within a mip level when a fragment covers more than one texel.
    pub minification: InputPin<DtySamplerFilter>,
    pub mipmap_mode: InputPin<DtyMipmapMode>,
    /// Per-axis wrapping; each `None` falls back to `SamplerAddressModes::default()`.
    pub address_mode_u: Option<InputPin<DtySamplerAddressMode>>,
    pub address_mode_v: Option<InputPin<DtySamplerAddressMode>>,
    pub address_mode_w: Option<InputPin<DtySamplerAddressMode>>,
    /// Max anisotropy. `1` = off; anything higher errors at execute unless every
    /// filter resolves to linear, which wgpu requires.
    pub anisotropy: u16,
}

impl OpSamplerDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        let mut inputs = vec![
            self.magnification.from,
            self.minification.from,
            self.mipmap_mode.from,
        ];
        for pin in [
            &self.address_mode_u,
            &self.address_mode_v,
            &self.address_mode_w,
        ]
        .into_iter()
        .flatten()
        {
            inputs.push(pin.from);
        }
        inputs
    }
}

pub type OpSampler = OpSamplerDesc;

impl Operation for OpSampler {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("Sampler")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let magnification: SamplerFilter = ctx.resolve_enum(self.magnification.from)?;
        let minification: SamplerFilter = ctx.resolve_enum(self.minification.from)?;
        let mipmap_mode: MipmapMode = ctx.resolve_enum(self.mipmap_mode.from)?;
        let defaults = SamplerAddressModes::default();
        let address_mode = |pin: &Option<InputPin<DtySamplerAddressMode>>,
                            unset: SamplerAddressMode|
         -> Result<wgpu::AddressMode> {
            match pin {
                Some(pin) => Ok(ctx.resolve_enum::<SamplerAddressMode>(pin.from)?.to_wgpu()),
                None => Ok(unset.to_wgpu()),
            }
        };
        let address_mode_u = address_mode(&self.address_mode_u, defaults.u)?;
        let address_mode_v = address_mode(&self.address_mode_v, defaults.v)?;
        let address_mode_w = address_mode(&self.address_mode_w, defaults.w)?;
        let (mipmap_filter, lod_max_clamp) = mipmap_mode.to_wgpu();
        // wgpu requires every filter mode to be linear for `anisotropy_clamp > 1`.
        // The filters arrive through pins, so only their resolved values can tell
        // us - hence the check here rather than at graph-build time.
        if self.anisotropy > 1
            && !(magnification == SamplerFilter::Linear
                && minification == SamplerFilter::Linear
                && mipmap_mode == MipmapMode::Linear)
        {
            return Err(format!(
                "a sampler with anisotropy {} needs every filter to be linear, but got \
                 magnification {magnification:?}, minification {minification:?}, mipmap \
                 {mipmap_mode:?} - either set all three to linear, or set anisotropy to 1 (off)",
                self.anisotropy
            )
            .into());
        }

        let sampler = ctx.wgpu.device.create_sampler(&wgpu::SamplerDescriptor {
            label: self.label.as_deref(),
            address_mode_u,
            address_mode_v,
            address_mode_w,
            mag_filter: magnification.to_wgpu(),
            min_filter: minification.to_wgpu(),
            mipmap_filter,
            lod_max_clamp,
            anisotropy_clamp: self.anisotropy,
            ..Default::default()
        });
        Ok(vec![Data::Sampler(sampler)])
    }

    fn kind(&self) -> OpKind {
        OpKind::Gpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}
