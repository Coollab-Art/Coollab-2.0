use crate::data_graph::*;
use crate::ir::*;
use crate::pin::*;
use runtime::operations::prelude::{
    DataType, DtySampler, MipmapMode, SamplerAddressModes, SamplerFilter,
};

pub const NO_ANISOTROPY: u16 = 1;

/// A `DtnSampler` whose settings are baked at graph-build time rather than fed
/// by producers. One `filter` covers both directions; a caller needing them to differ should use
/// `DtnSampler`, which is also the way to drive a setting from a stored value. See
/// `157-Shared Compiler Helpers.md`.
#[derive(Debug, Clone, DataNode)]
pub struct DtnConstantSampler {
    pub label: Option<String>,
    filter: SamplerFilter,
    mipmap_mode: MipmapMode,
    anisotropy: u16,
    address_modes: SamplerAddressModes,
}

impl DtnConstantSampler {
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
        }
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("sampler", DataType::SAMPLER)]
    }
}

impl TypedDataNode for DtnConstantSampler {
    type Outputs = OutputPin<DtySampler>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let mut sampler = DtnSampler::new();
        sampler.label = self.label;
        let filter = graph.add_node(DtnConstant::new(self.filter));
        sampler.magnification.connect(filter);
        sampler.minification.connect(filter);
        sampler
            .mipmap_mode
            .connect(graph.add_node(DtnConstant::new(self.mipmap_mode)));
        sampler.set_address_mode_u(graph.add_node(DtnConstant::new(self.address_modes.u)));
        sampler.set_address_mode_v(graph.add_node(DtnConstant::new(self.address_modes.v)));
        sampler.set_address_mode_w(graph.add_node(DtnConstant::new(self.address_modes.w)));
        sampler.anisotropy = self.anisotropy;
        graph.add_node(sampler)
    }
}
