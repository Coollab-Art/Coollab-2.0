use crate::prelude::*;

#[derive(Debug, Clone)]
pub enum RuntimeNodeDesc {
    FullscreenShader(RtnFullscreenShaderDesc),
    LoadImage(RtnLoadImageDesc),
    Transparent,
}

#[derive(Debug, Clone)]
pub struct RtnFullscreenShaderDesc {
    pub pipeline: FullscreenPipelineDesc,
    pub bind_groups: Vec<BindGroupDesc>, // TODO there should be one vec of BindGroupDesc per pass
                                         // passes: Vec<RenderTargetId>,
                                         // internal_render_targets: Vec,
}

#[derive(Debug, Clone)]
pub struct RtnLoadImageDesc {
    // TODO The "load image" node should have an option to choose if we hot reload or not. By default it should be "Only in Preview", so that when exporting a final project we don't spend time checking
    pub path: PathBuf, // TODO should be a Variable, so that we can change it with OSC at runtime
    pub is_hot_reloaded: bool,
}
