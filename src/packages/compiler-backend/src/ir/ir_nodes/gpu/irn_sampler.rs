use crate::ir::{
    ConnectInto, InputPin, InputPinView, IrNodeView, IrOutputPin, connected_pin, impl_ir_node,
};
use runtime::operations::prelude::*;

/// See `134-Sampler as IR Node.md`.
#[derive(Debug, Clone)]
pub struct IrnSampler {
    pub label: Option<String>,
    pub input_pins: SamplerPins,
    /// Max anisotropy. `1` = off; a higher value takes effect only when every
    /// filter resolves to linear (wgpu's rule) and is only worth raising for a
    /// perspective surface sampled at a grazing angle.
    pub anisotropy: u16,
}

impl Default for IrnSampler {
    fn default() -> Self {
        Self {
            label: None,
            input_pins: SamplerPins::default(),
            anisotropy: 1, // off
        }
    }
}

impl IrnSampler {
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
        self.input_pins.address_mode_u = Some(pin);
        result
    }

    pub fn set_address_mode_v<P: ConnectInto<DtySamplerAddressMode>>(
        &mut self,
        producer: P,
    ) -> P::Output {
        let (pin, result) = connected_pin("address_mode_v", producer);
        self.input_pins.address_mode_v = Some(pin);
        result
    }

    pub fn set_address_mode_w<P: ConnectInto<DtySamplerAddressMode>>(
        &mut self,
        producer: P,
    ) -> P::Output {
        let (pin, result) = connected_pin("address_mode_w", producer);
        self.input_pins.address_mode_w = Some(pin);
        result
    }
}

#[derive(Debug, Clone)]
pub struct SamplerPins {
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
}

impl Default for SamplerPins {
    fn default() -> Self {
        Self {
            magnification: InputPin::new("magnification"),
            minification: InputPin::new("minification"),
            mipmap_mode: InputPin::new("mipmap_mode"),
            address_mode_u: None,
            address_mode_v: None,
            address_mode_w: None,
        }
    }
}

impl IrNodeView for IrnSampler {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        let mut pins: Vec<&dyn InputPinView> = vec![
            &self.input_pins.magnification,
            &self.input_pins.minification,
            &self.input_pins.mipmap_mode,
        ];
        pins.extend(
            [
                &self.input_pins.address_mode_u,
                &self.input_pins.address_mode_v,
                &self.input_pins.address_mode_w,
            ]
            .into_iter()
            .flatten()
            .map(|pin| pin as &dyn InputPinView),
        );
        pins
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        let mut pins: Vec<&mut dyn InputPinView> = vec![
            &mut self.input_pins.magnification,
            &mut self.input_pins.minification,
            &mut self.input_pins.mipmap_mode,
        ];
        pins.extend(
            [
                &mut self.input_pins.address_mode_u,
                &mut self.input_pins.address_mode_v,
                &mut self.input_pins.address_mode_w,
            ]
            .into_iter()
            .flatten()
            .map(|pin| pin as &mut dyn InputPinView),
        );
        pins
    }
    fn output_pins(&self) -> Vec<IrOutputPin> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(boxed IrnSampler => Sampler, Sampler);
