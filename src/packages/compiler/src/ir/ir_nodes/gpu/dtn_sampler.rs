use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::{ConnectInto, InputPin};
use runtime::operations::prelude::*;

/// See `134-Sampler as IR Node.md`.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnSampler {
    pub label: Option<String>,
    /// Filtering when a fragment covers less than one texel.
    pub magnification: InputPin<DtySamplerFilter>,
    /// Filtering within a level when a fragment covers more than one texel.
    pub minification: InputPin<DtySamplerFilter>,
    pub mipmap_mode: InputPin<DtyMipmapMode>,
    /// Per-axis wrapping, each set independently (or all at once via
    /// `set_address_mode`); unset clamps to the edge.
    pub(crate) address_mode_u: Option<InputPin<DtySamplerAddressMode>>,
    pub(crate) address_mode_v: Option<InputPin<DtySamplerAddressMode>>,
    pub(crate) address_mode_w: Option<InputPin<DtySamplerAddressMode>>,
    /// Max anisotropy. `1` = off; a higher value takes effect only when every
    /// filter resolves to linear (wgpu's rule) and is only worth raising for a
    /// perspective surface sampled at a grazing angle.
    pub anisotropy: u16,
}

impl Default for DtnSampler {
    fn default() -> Self {
        dtn_sampler_with_pins!({
            label: None,
            address_mode_u: None,
            address_mode_v: None,
            address_mode_w: None,
            anisotropy: 1, // off
        })
    }
}

impl DtnSampler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Wrap all three axes with `producer`'s mode - the common case. Unset, an
    /// axis clamps to the edge. Deliberately restricted to a producer that
    /// connects infallibly (a statically-typed one), so there is no per-axis
    /// `Result` for this to swallow; a runtime-typed producer goes through
    /// `set_address_mode_u`/`_v`/`_w`, which each hand their check back.
    pub fn set_address_mode<P>(&mut self, producer: P)
    where
        P: ConnectInto<DtySamplerAddressMode, Output = ()> + Copy,
    {
        self.set_address_mode_u(producer);
        self.set_address_mode_v(producer);
        self.set_address_mode_w(producer);
    }
}

impl_ir_node!(boxed DtnSampler => Sampler, Sampler);
