use crate::ir::{ConnectInto, DataNode, InputPin, connected_pin, impl_ir_node};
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
    pub address_mode_u: Option<InputPin<DtySamplerAddressMode>>,
    pub address_mode_v: Option<InputPin<DtySamplerAddressMode>>,
    pub address_mode_w: Option<InputPin<DtySamplerAddressMode>>,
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

    pub fn set_address_mode_u<P: ConnectInto<DtySamplerAddressMode>>(
        &mut self,
        producer: P,
    ) -> P::Output {
        let (pin, result) = connected_pin("address_mode_u", producer);
        self.address_mode_u = Some(pin);
        result
    }

    pub fn set_address_mode_v<P: ConnectInto<DtySamplerAddressMode>>(
        &mut self,
        producer: P,
    ) -> P::Output {
        let (pin, result) = connected_pin("address_mode_v", producer);
        self.address_mode_v = Some(pin);
        result
    }

    pub fn set_address_mode_w<P: ConnectInto<DtySamplerAddressMode>>(
        &mut self,
        producer: P,
    ) -> P::Output {
        let (pin, result) = connected_pin("address_mode_w", producer);
        self.address_mode_w = Some(pin);
        result
    }
}

impl_ir_node!(boxed DtnSampler => Sampler, Sampler);
