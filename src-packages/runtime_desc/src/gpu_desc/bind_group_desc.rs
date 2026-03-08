use crate::prelude::*;

#[derive(Debug, Clone)]
pub enum BindGroupEntryDesc {
    UniformBuffer { node_id: RuntimeNodeId },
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
    // TODO flags to tell which info we need to send in a UBO alongside? (width, height, aspect_ratio, inverse_aspect_ratio, color/alpha space??)
}

#[derive(Debug, Clone)]
pub enum Texture2dSourceDesc {
    RuntimeNode { id: RuntimeNodeId },
    PingPongRead { resource_id: ResourceId },
    FlatColor { r: f32, g: f32, b: f32, a: f32 },
}

impl Texture2dSourceDesc {
    pub fn rgba(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self::FlatColor { r, g, b, a }
    }
}

impl BindGroupDesc {
    pub fn collect_nodes_we_depend_on(&self, deps: &mut Vec<RuntimeNodeId>) {
        for entry in &self.entries {
            match entry {
                BindGroupEntryDesc::UniformBuffer { node_id } => {
                    deps.push(node_id.clone());
                }
                BindGroupEntryDesc::Texture2d(desc) => match &desc.source {
                    Texture2dSourceDesc::RuntimeNode { id } => deps.push(id.clone()),
                    Texture2dSourceDesc::PingPongRead { .. }
                    | Texture2dSourceDesc::FlatColor { .. } => {}
                },
            }
        }
    }
}
