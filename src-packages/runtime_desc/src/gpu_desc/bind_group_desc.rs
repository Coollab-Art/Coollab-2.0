use crate::prelude::*;

#[derive(Debug, Clone)]
pub enum BindGroupDesc {
    UniformBuffer { node_id: RuntimeNodeId },
    Texture2d(Texture2dDesc),
}

#[derive(Debug, Clone)]
pub struct Texture2dDesc {
    pub source: Texture2dSourceDesc,
    // TODO flags to tell which info we need to send in a UBO alongside? (width, height, aspect_ratio, inverse_aspect_ratio, color/alpha space??)
}
// TODO create a big library/pool with all the render targets, that we can access from anywhere. Also do a TextureLibrary for imported files. And then the fullscreen_pipeline shouldn't handle creating the textures, just binding the right one at the right time from the RtPool or the TextureLib. NB: the sources shouldn't even be stored in the pipeline, because we might want to reuse the same pipeline with different sources (e.g. ISF multipass, sometimes the rt will be dummy while we render into it, and then it will be the actual texture). Also we can store the whole BindGroup, not just the texture, since the BindGroup will also have a uniform buffer with the width and height, which everyone will need (But they might use different samplers, we probably should create one BindGroup per sampler)

#[derive(Debug, Clone)]
pub enum Texture2dSourceDesc {
    RuntimeNode { id: RuntimeNodeId },
}

impl BindGroupDesc {
    pub fn collect_dependencies(&self, deps: &mut Vec<RuntimeNodeId>) {
        match self {
            BindGroupDesc::UniformBuffer { node_id } => {
                deps.push(node_id.clone());
            }
            BindGroupDesc::Texture2d(desc) => match &desc.source {
                Texture2dSourceDesc::RuntimeNode { id } => deps.push(id.clone()),
            },
        }
    }
}
