use crate::prelude::*;

#[derive(Debug, Clone)]
pub enum BindGroupEntryDesc {
    UniformBuffer(DataSource),
    Texture2d(Texture2dDesc),
}

#[derive(Debug, Clone)]
pub struct BindGroupDesc {
    pub entries: Vec<BindGroupEntryDesc>,
}

#[derive(Debug, Clone)]
pub struct Texture2dDesc {
    pub source: DataSource,
    pub filter: wgpu::FilterMode,
    // TODO(RuntimeDesc) flags to tell which info we need to send in a UBO alongside? (width, height, aspect_ratio, inverse_aspect_ratio, color/alpha space??)
}

impl BindGroupDesc {
    pub fn collect_nodes_we_depend_on(&self, deps: &mut Vec<RuntimeNodeIndex>) {
        for entry in &self.entries {
            match entry {
                BindGroupEntryDesc::UniformBuffer(source) => source.collect_node_we_depend_on(deps),
                BindGroupEntryDesc::Texture2d(desc) => desc.source.collect_node_we_depend_on(deps),
            }
        }
    }
}
