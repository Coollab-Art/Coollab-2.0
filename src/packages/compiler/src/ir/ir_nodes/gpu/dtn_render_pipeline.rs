use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::{ConnectInto, InputPin, InputPinGroup, InputPinView, connected_pin};
use runtime::operations::prelude::*;
use runtime::operations::wgpu;

#[derive(Debug, Clone)]
pub struct BindGroupLayoutSlot {
    pub group_index: u32,
    pub layout: InputPin<DtyBindGroupLayout>,
}

/// A colour target of a pipeline, `wgpu::ColorTargetState` but for its
/// format, which may come from a pin.
#[derive(Debug, Clone)]
pub struct ColorTargetSlot {
    pub format: TargetFormatSlot,
    pub blend: Option<wgpu::BlendState>,
    pub write_mask: wgpu::ColorWrites,
}

/// The format a pipeline renders a colour target in.
#[derive(Debug, Clone)]
pub enum TargetFormatSlot {
    Fixed(wgpu::TextureFormat),
    /// The format of the encoding its pin gives, known only at runtime (the
    /// join of the images a pass renders from, `DtnJoinImageEncodings`): the
    /// runtime links a pipeline for each format it gives.
    OfEncoding(InputPin<DtyImageEncoding>),
}

/// Links a vertex + fragment shader module into a render pipeline, against the
/// bind-group layouts arriving through pins. Outputs a `RenderPipeline`, which
/// carries those layouts on to the render pass building its bind groups.
/// See `101-MakeShader and MakeRenderPipeline Nodes.md`.
#[derive(Debug, Clone, DataNode)]
pub struct DtnRenderPipeline {
    pub label: Option<String>,
    pub primitive: wgpu::PrimitiveState,
    /// In `@location` order: target N is `@location(N)`.
    #[data_node(pin_group)]
    pub(crate) color_targets: Vec<ColorTargetSlot>,
    pub depth_stencil_state: Option<wgpu::DepthStencilState>,
    pub vertex_shader: InputPin<DtyShader>,
    pub fragment_shader: InputPin<DtyShader>,
    /// Order-independent; each layout carries the `@group(N)` it occupies, and
    /// codegen rebuilds the positional array wgpu wants from it. An empty group
    /// simply has no entry.
    #[data_node(pin_in = "layout")]
    pub(crate) bind_group_layouts: Vec<BindGroupLayoutSlot>,
    /// Index N is the slot the Nth vertex buffer the render pass binds must match.
    /// See `146-Vertex Buffer Layout as Config.md`.
    pub vertex_buffer_layouts: Vec<VertexBufferLayoutDesc>,
}

impl DtnRenderPipeline {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds the next colour target, at the next `@location`.
    pub fn add_color_target(&mut self, target: impl Into<wgpu::ColorTargetState>) {
        let target = target.into();
        self.color_targets.push(ColorTargetSlot {
            format: TargetFormatSlot::Fixed(target.format),
            blend: target.blend,
            write_mask: target.write_mask,
        });
    }

    /// Adds the next colour target, at the next `@location`, in the format of
    /// the encoding `encoding` gives at runtime (pin named
    /// `color_target_N_encoding` after its location), replacing what it
    /// renders over and writing every channel, as a target given a
    /// `wgpu::TextureFormat` does. Not blending at all, rather than blending
    /// with `BlendState::REPLACE`: a 32-bit float format can't blend.
    pub fn add_color_target_of_encoding<P: ConnectInto<DtyImageEncoding>>(
        &mut self,
        encoding: P,
    ) -> P::Output {
        let location = self.color_targets.len();
        let (pin, result) = connected_pin(format!("color_target_{location}_encoding"), encoding);
        self.color_targets.push(ColorTargetSlot {
            format: TargetFormatSlot::OfEncoding(pin),
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        });
        result
    }

    /// Link a bind-group layout at `@group(N)` (pin named `bind_group_layout_N`
    /// after it). Order-independent; an empty group simply has no entry.
    /// Codegen errors on two layouts at one group.
    pub fn add_bind_group_layout<P: ConnectInto<DtyBindGroupLayout>>(
        &mut self,
        group_index: u32,
        producer: P,
    ) -> P::Output {
        let (pin, result) = connected_pin(format!("bind_group_layout_{group_index}"), producer);
        self.bind_group_layouts.push(BindGroupLayoutSlot {
            group_index,
            layout: pin,
        });
        result
    }
}

/// The pins of the targets whose format comes from one.
impl InputPinGroup for Vec<ColorTargetSlot> {
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        (self.iter())
            .filter_map(|target| match &target.format {
                TargetFormatSlot::Fixed(_) => None,
                TargetFormatSlot::OfEncoding(pin) => Some(pin as &dyn InputPinView),
            })
            .collect()
    }

    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        (self.iter_mut())
            .filter_map(|target| match &mut target.format {
                TargetFormatSlot::Fixed(_) => None,
                TargetFormatSlot::OfEncoding(pin) => Some(pin as &mut dyn InputPinView),
            })
            .collect()
    }
}

/// Returns a `wgpu::DepthStencilState` initialized with standard 3D rendering defaults
/// (depth write enabled, compare Less, default stencil/bias).
pub fn default_depth_stencil_state(format: wgpu::TextureFormat) -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        format,
        depth_write_enabled: Some(true),
        depth_compare: Some(wgpu::CompareFunction::Less),
        stencil: wgpu::StencilState::default(),
        bias: wgpu::DepthBiasState::default(),
    }
}

impl_ir_node!(boxed DtnRenderPipeline => DtyRenderPipeline, RenderPipeline);
