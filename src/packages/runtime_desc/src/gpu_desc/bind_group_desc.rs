use crate::prelude::*;

#[derive(Debug, Clone)]
pub enum BindGroupEntryDesc {
    UniformBuffer { node_index: RuntimeNodeIndex },
    Texture2d(Texture2dDesc),
}

#[derive(Debug, Clone)]
pub struct BindGroupDesc {
    pub entries: Vec<BindGroupEntryDesc>,
}

#[derive(Debug, Clone)]
pub struct Texture2dDesc {
    pub source: Texture2dSourceDesc,
    pub filter: wgpu::FilterMode,
    // TODO(RuntimeDesc) flags to tell which info we need to send in a UBO alongside? (width, height, aspect_ratio, inverse_aspect_ratio, color/alpha space??)
}

#[derive(Debug, Clone)]
pub enum Texture2dSourceDesc {
    RuntimeNode { index: RuntimeNodeIndex },
    PingPongRead { resource_index: ResourceIndex },
    FlatColor { r: f32, g: f32, b: f32, a: f32 },
    InputPin { pin_index: usize },
}

impl Texture2dSourceDesc {
    pub fn rgba(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self::FlatColor { r, g, b, a }
    }
}

impl BindGroupDesc {
    pub fn collect_nodes_we_depend_on(&self, deps: &mut Vec<RuntimeNodeIndex>) {
        for entry in &self.entries {
            match entry {
                BindGroupEntryDesc::UniformBuffer { node_index } => {
                    deps.push(*node_index);
                }
                BindGroupEntryDesc::Texture2d(desc) => match &desc.source {
                    Texture2dSourceDesc::RuntimeNode { index } => deps.push(*index),
                    Texture2dSourceDesc::PingPongRead { .. }
                    | Texture2dSourceDesc::FlatColor { .. }
                    | Texture2dSourceDesc::InputPin { .. } => {}
                },
            }
        }
    }
}
