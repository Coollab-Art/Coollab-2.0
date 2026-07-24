use crate::ir::{
    ConnectInto, InputPin, InputPinView, IrNodeView, IrOutputPin, OutputPin, connected_pin,
    impl_ir_node,
};
use runtime::operations::prelude::*;
use runtime::operations::wgpu;

/// Links a vertex + fragment shader module into a render pipeline, against the
/// bind-group layouts arriving through pins (position = group index, a wgpu
/// requirement; a `None` slot is an empty `@group(N)` needing no bind group) -
/// the same `IrnBindGroupLayout` nodes the bind groups are built from, so the
/// layout is shared by identity. Outputs a `RenderPipeline`.
/// See `101-MakeShader and MakeRenderPipeline Nodes.md`.
#[derive(Debug, Clone)]
pub struct IrnRenderPipeline {
    pub label: Option<String>,
    pub color_targets: Vec<wgpu::ColorTargetState>,
    pub depth_format: Option<wgpu::TextureFormat>,
    pub vertex_shader: InputPin<DtyShader>,
    pub fragment_shader: InputPin<DtyShader>,
    /// Dynamic-arity: one slot per `@group(N)`, position = group index; `None`
    /// is an empty group.
    pub bind_group_layouts: Vec<Option<InputPin<DtyBindGroupLayout>>>,
    /// Built via `add_vertex_buffer_layout` so the node owns each pin's name
    /// (see the "node owns its pins' metadata" rule in `1-ir-architecture.md`).
    pub(crate) vertex_buffer_layouts: Vec<InputPin<DtyVertexBufferLayout>>,
}

impl IrnRenderPipeline {
    /// The dynamic-arity layout pins are wired here from their producers
    /// (see `89-Operation Pin Constructors.md`).
    pub fn new(
        color_targets: Vec<wgpu::ColorTargetState>,
        depth_format: Option<wgpu::TextureFormat>,
        bind_group_layouts: Vec<Option<OutputPin<DtyBindGroupLayout>>>,
    ) -> Self {
        Self {
            label: None,
            color_targets,
            depth_format,
            vertex_shader: InputPin::new("vertex_shader"),
            fragment_shader: InputPin::new("fragment_shader"),
            bind_group_layouts: bind_group_layouts
                .into_iter()
                .enumerate()
                .map(|(group_index, producer)| {
                    producer.map(|producer| {
                        connected_pin(format!("bind_group_layout_{group_index}"), producer).0
                    })
                })
                .collect(),
            vertex_buffer_layouts: Vec::new(),
        }
    }

    /// Add a vertex-buffer layout (auto-named `vertex_buffer_layout_N`; the
    /// position is the `@location` base the buffer binds at). Same return
    /// convention as `InputPin::connect`.
    pub fn add_vertex_buffer_layout<P: ConnectInto<DtyVertexBufferLayout>>(
        &mut self,
        producer: P,
    ) -> P::Output {
        let (pin, result) = connected_pin(
            format!("vertex_buffer_layout_{}", self.vertex_buffer_layouts.len()),
            producer,
        );
        self.vertex_buffer_layouts.push(pin);
        result
    }
}

impl IrNodeView for IrnRenderPipeline {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        let mut pins: Vec<&dyn InputPinView> = vec![&self.vertex_shader, &self.fragment_shader];
        pins.extend(
            self.bind_group_layouts
                .iter()
                .flatten()
                .map(|pin| pin as &dyn InputPinView),
        );
        pins.extend(
            self.vertex_buffer_layouts
                .iter()
                .map(|pin| pin as &dyn InputPinView),
        );
        pins
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        let mut pins: Vec<&mut dyn InputPinView> =
            vec![&mut self.vertex_shader, &mut self.fragment_shader];
        pins.extend(
            self.bind_group_layouts
                .iter_mut()
                .flatten()
                .map(|pin| pin as &mut dyn InputPinView),
        );
        pins.extend(
            self.vertex_buffer_layouts
                .iter_mut()
                .map(|pin| pin as &mut dyn InputPinView),
        );
        pins
    }
    fn output_pins(&self) -> Vec<IrOutputPin> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(boxed IrnRenderPipeline => RenderPipeline, RenderPipeline);
