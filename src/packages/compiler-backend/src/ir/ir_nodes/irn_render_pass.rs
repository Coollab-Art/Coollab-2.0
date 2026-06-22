use crate::ir::{InputPinView, IrInputPin, IrNodeView, IrOutputPin, image_output};
use runtime::operations::prelude::*;
use runtime::operations::wgpu;

#[derive(Debug, Clone)]
pub struct IrnRenderPass {
    pub label: Option<String>,
    pub pipeline: IrInputPin<dtype::RenderPipeline>,
    pub bind_groups: Vec<IrBindGroup>,
    pub output_target: OutputTargetDesc,
    pub vertex_count: u32,
    pub render_size: IrInputPin<dtype::ImageSize>,
}

impl IrnRenderPass {
    /// The dynamic-arity bind-group pins are passed in
    /// already wired (see `89-Operation Pin Constructors.md`).
    pub fn new(
        label: Option<String>,
        bind_groups: Vec<IrBindGroup>,
        output_target: OutputTargetDesc,
        vertex_count: u32,
    ) -> Self {
        Self {
            label,
            pipeline: IrInputPin::new("pipeline"),
            bind_groups,
            output_target,
            vertex_count,
            render_size: IrInputPin::new("render_size"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct IrBindGroup {
    pub entries: Vec<IrBindGroupEntry>,
}

impl IrBindGroup {
    /// The layout shape (binding kinds, in order) this bind group fits into,
    /// for the `IrnMakeRenderPipeline` that builds the matching pipeline. Mirrors
    /// the runtime's `BindGroupDesc::layout` so the two never drift.
    pub fn layout(&self) -> BindGroupLayoutDesc {
        BindGroupLayoutDesc {
            entries: self
                .entries
                .iter()
                .map(|entry| match entry {
                    IrBindGroupEntry::UniformBuffer(_) => BindGroupLayoutEntryDesc::UniformBuffer,
                    IrBindGroupEntry::Texture2d { .. } => BindGroupLayoutEntryDesc::Texture2D,
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum IrBindGroupEntry {
    UniformBuffer(IrInputPin<dtype::UniformBuffer>),
    Texture2d {
        source: IrInputPin<dtype::Image>,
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
        let mut pins: Vec<&dyn InputPinView> = vec![&self.pipeline];
        pins.extend(
            self.bind_groups
                .iter()
                .flat_map(|group| group.entries.iter().map(|entry| entry.pin())),
        );
        pins.push(&self.render_size);
        pins
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        let mut pins: Vec<&mut dyn InputPinView> = vec![&mut self.pipeline];
        pins.extend(
            self.bind_groups
                .iter_mut()
                .flat_map(|group| group.entries.iter_mut().map(|entry| entry.pin_mut())),
        );
        pins.push(&mut self.render_size);
        pins
    }
    fn output_pins(&self) -> Vec<IrOutputPin> {
        image_output()
    }
}
