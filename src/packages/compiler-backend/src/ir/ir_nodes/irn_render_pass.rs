use crate::ir::{
    InputPin, InputPinView, IrNodeView, IrOutputPin, OutputPin, connected_indexed_pin, impl_ir_node,
};
use runtime::operations::prelude::*;

#[derive(Debug, Clone)]
pub struct IrnRenderPass {
    pub label: Option<String>,
    pub pipeline: InputPin<dtype::RenderPipeline>,
    /// Each bind group paired with the `@group(N)` index it is set at.
    /// Order-independent. An empty group simply has no entry.
    pub bind_groups: Vec<(u32, InputPin<dtype::BindGroup>)>,
    /// Number of vertices drawn when no vertex buffer is plugged (fullscreen
    /// triangle / ISF custom-vertex quad); with vertex buffers the count comes
    /// from the first buffer.
    pub vertex_count: u32,
    pub render_size: InputPin<dtype::ImageSize>,
    pub depth_texture: Option<InputPin<dtype::Image>>,
    pub color_attachments: Vec<InputPin<dtype::Image>>,
    pub vertex_buffers: Vec<InputPin<dtype::VertexBuffer>>,
    pub index_buffer: InputPin<dtype::IndexBuffer>,
    pub instance_end: Option<InputPin<dtype::Uint>>,
    pub instance_start: Option<InputPin<dtype::Uint>>,
}

impl IrnRenderPass {
    /// The dynamic-arity bind-group pins are wired here from their producers
    /// (see `89-Operation Pin Constructors.md`), each tagged with its
    /// `@group(N)` index.
    pub fn new(
        label: Option<String>,
        bind_groups: Vec<(u32, OutputPin<dtype::BindGroup>)>,
        vertex_count: u32,
    ) -> Self {
        Self {
            label,
            pipeline: InputPin::new("pipeline"),
            bind_groups: bind_groups
                .into_iter()
                .map(|(group_index, producer)| {
                    (
                        group_index,
                        connected_indexed_pin("bind_group", group_index, producer),
                    )
                })
                .collect(),
            vertex_count,
            render_size: InputPin::new("render_size"),
            depth_texture: None,
            color_attachments: Vec::new(),
            vertex_buffers: Vec::new(),
            index_buffer: InputPin::new("index_buffer"),
            instance_end: None,
            instance_start: None,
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
                .map(|(_, pin)| pin as &dyn InputPinView),
        );
        pins.push(&self.render_size);
        if let Some(pin) = &self.depth_texture {
            pins.push(pin as &dyn InputPinView);
        }
        pins.extend(
            self.color_attachments
                .iter()
                .map(|pin| pin as &dyn InputPinView),
        );
        pins.extend(
            self.vertex_buffers
                .iter()
                .map(|pin| pin as &dyn InputPinView),
        );
        pins.push(&self.index_buffer);
        if let Some(pin) = &self.instance_end {
            pins.push(pin as &dyn InputPinView);
        }
        if let Some(pin) = &self.instance_start {
            pins.push(pin as &dyn InputPinView);
        }
        pins
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        let mut pins: Vec<&mut dyn InputPinView> = vec![&mut self.pipeline];
        pins.extend(
            self.bind_groups
                .iter_mut()
                .map(|(_, pin)| pin as &mut dyn InputPinView),
        );
        pins.push(&mut self.render_size);
        if let Some(pin) = &mut self.depth_texture {
            pins.push(pin as &mut dyn InputPinView);
        }
        pins.extend(
            self.color_attachments
                .iter_mut()
                .map(|pin| pin as &mut dyn InputPinView),
        );
        pins.extend(
            self.vertex_buffers
                .iter_mut()
                .map(|pin| pin as &mut dyn InputPinView),
        );
        pins.push(&mut self.index_buffer);
        if let Some(pin) = &mut self.instance_end {
            pins.push(pin as &mut dyn InputPinView);
        }
        if let Some(pin) = &mut self.instance_start {
            pins.push(pin as &mut dyn InputPinView);
        }
        pins
    }
    fn output_pins(&self) -> Vec<IrOutputPin> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(boxed IrnRenderPass => Image, RenderPass);
