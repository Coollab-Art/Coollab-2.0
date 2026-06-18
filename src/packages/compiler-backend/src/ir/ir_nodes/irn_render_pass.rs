use crate::ir::{image_output, InputPinView, IrInputPin, IrNodeView, IrOutputPin};
use runtime::operations::prelude::*;
use runtime::operations::wgpu;

#[derive(Debug, Clone)]
pub struct IrnRenderPass {
    pub label: Option<String>,
    pub pipeline: RenderPipelineDesc,
    pub bind_groups: Vec<IrBindGroup>,
    pub output_target: OutputTargetDesc,
    pub output_format: wgpu::TextureFormat,
    pub render_size: IrInputPin<data_type::ImageSize>,
}

impl IrnRenderPass {
    /// Builds the `render_size` pin (owning its name); the caller connects it.
    /// The dynamic-arity bind-group pins are passed in already wired (see
    /// `89-Operation Pin Constructors.md`).
    pub fn new(
        label: Option<String>,
        pipeline: RenderPipelineDesc,
        bind_groups: Vec<IrBindGroup>,
        output_target: OutputTargetDesc,
        output_format: wgpu::TextureFormat,
    ) -> Self {
        Self {
            label,
            pipeline,
            bind_groups,
            output_target,
            output_format,
            render_size: IrInputPin::new("render_size"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct IrBindGroup {
    pub entries: Vec<IrBindGroupEntry>,
}

#[derive(Debug, Clone)]
pub enum IrBindGroupEntry {
    UniformBuffer(IrInputPin<data_type::UniformBuffer>),
    Texture2d {
        source: IrInputPin<data_type::Image>,
        filter: wgpu::FilterMode,
    },
}

impl IrBindGroupEntry {
    // Dynamic-arity bind-group entries own their pin names here, the way
    // fixed-arity ops own theirs in `new()`. See `89-Operation Pin Constructors.md`.

    /// A uniform-buffer entry plugged into `from` (owns the `"uniforms"` pin name).
    pub fn uniform_buffer(from: IrPinRef) -> Self {
        let mut pin = IrInputPin::new("uniforms");
        pin.connect_raw(from);
        IrBindGroupEntry::UniformBuffer(pin)
    }

    /// A texture entry plugged into `from` (owns the `"texture"` pin name).
    pub fn texture_2d(from: IrPinRef, filter: wgpu::FilterMode) -> Self {
        let mut source = IrInputPin::new("texture");
        source.connect_raw(from);
        IrBindGroupEntry::Texture2d { source, filter }
    }

    fn pin(&self) -> &dyn InputPinView {
        match self {
            IrBindGroupEntry::UniformBuffer(pin) => pin,
            IrBindGroupEntry::Texture2d { source, .. } => source,
        }
    }
    fn pin_mut(&mut self) -> &mut dyn InputPinView {
        match self {
            IrBindGroupEntry::UniformBuffer(pin) => pin,
            IrBindGroupEntry::Texture2d { source, .. } => source,
        }
    }
}

impl IrNodeView for IrnRenderPass {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        let mut pins: Vec<&dyn InputPinView> = self
            .bind_groups
            .iter()
            .flat_map(|group| group.entries.iter().map(|entry| entry.pin()))
            .collect();
        pins.push(&self.render_size);
        pins
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        let mut pins: Vec<&mut dyn InputPinView> = self
            .bind_groups
            .iter_mut()
            .flat_map(|group| group.entries.iter_mut().map(|entry| entry.pin_mut()))
            .collect();
        pins.push(&mut self.render_size);
        pins
    }
    fn output_pins(&self) -> Vec<IrOutputPin> {
        image_output()
    }
}
