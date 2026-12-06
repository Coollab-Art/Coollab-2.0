use crate::hir_graph::*;
use crate::ir::*;
use crate::pin::*;
use runtime::operations::prelude::{
    DataType, DtySampler, DtySamplerAddressMode, MipmapMode, SamplerAddressModes, SamplerFilter,
};

pub const NO_ANISOTROPY: u16 = 1;

/// A `HirSampler` whose settings are baked at graph-build time rather than fed
/// by producers - but its address mode, which a producer may feed for every axis
/// (`address_mode`: an image's span read as a function, `HirReadImageSpan`). One `filter` covers
/// both directions; a caller needing them to differ should use `HirSampler`, which is also the way
/// to drive another setting from a stored value. See `157-Shared Compiler Helpers.md`.
#[derive(Debug, Clone, HirNode)]
pub struct HirConstantSampler {
    pub label: Option<String>,
    filter: SamplerFilter,
    mipmap_mode: MipmapMode,
    anisotropy: u16,
    address_modes: SamplerAddressModes,
    /// The address mode of every axis, where it is plugged, instead of `address_modes`.
    pub(crate) address_mode: Option<InputPin<DtySamplerAddressMode>>,
}

impl HirConstantSampler {
    /// `anisotropy` is a max sample count, `1` meaning off - it only takes effect
    /// when `filter` is `Linear` (wgpu's rule), and is only worth raising for a
    /// perspective surface sampled at a grazing angle.
    pub fn new(
        filter: SamplerFilter,
        mipmap_mode: MipmapMode,
        anisotropy: u16,
        address_modes: SamplerAddressModes,
    ) -> Self {
        Self {
            label: None,
            filter,
            mipmap_mode,
            anisotropy,
            address_modes,
            address_mode: None,
        }
    }

    /// Linear in both directions and between levels, as a hand bilinear filter reads one level:
    /// what a function reading an image filters it with in the hardware (`ImageFilter::Hardware`),
    /// wrapping as `address_mode` says. A read of level 0 alone builds no mip chain.
    pub(crate) fn linear(address_mode: OutputPin<DtySamplerAddressMode>) -> Self {
        let mut sampler = Self::new(
            SamplerFilter::Linear,
            MipmapMode::Linear,
            NO_ANISOTROPY,
            SamplerAddressModes::default(),
        );
        sampler.set_address_mode(address_mode);
        sampler
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("sampler", DataType::SAMPLER)]
    }
}

impl TypedHirNode for HirConstantSampler {
    type Outputs = OutputPin<DtySampler>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let mut sampler = HirSampler::new();
        sampler.label = self.label;
        let filter = graph.add_node(HirConstant::new(self.filter));
        sampler.magnification.connect(filter);
        sampler.minification.connect(filter);
        sampler
            .mipmap_mode
            .connect(graph.add_node(HirConstant::new(self.mipmap_mode)));
        match self.address_mode.as_ref().and_then(|pin| pin.from()) {
            Some(address_mode) => {
                sampler.set_address_mode(OutputPin::<DtySamplerAddressMode>::new(address_mode));
            }
            None => {
                sampler.set_address_mode_u(graph.add_node(HirConstant::new(self.address_modes.u)));
                sampler.set_address_mode_v(graph.add_node(HirConstant::new(self.address_modes.v)));
                sampler.set_address_mode_w(graph.add_node(HirConstant::new(self.address_modes.w)));
            }
        }
        sampler.anisotropy = self.anisotropy;
        graph.add_node(sampler)
    }
}
