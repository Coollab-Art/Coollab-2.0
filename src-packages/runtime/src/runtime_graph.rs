use crate::prelude::*;
// TODO make a folder with all the RuntimeGraph stuff, and keep image_exporter and Output out of it
use crate::{
    gpu::rtn_fullscreen_shader::RtnFullscreenShader, prelude::*, rtn_load_image::RtnLoadImage,
    rtn_transparent::RtnTransparent, runtime_node::RuntimeNode,
};

#[derive(Debug)]
pub struct RuntimeGraph {
    nodes: HashMap<RuntimeNodeId, Arc<Mutex<dyn RuntimeNode>>>, // TODO could be box instead of arc if we figure out how the get method can return a reference instead of arc without having lifetime problems
}

impl RuntimeGraph {
    pub fn new(ctx: &WgpuContext, desc: &RuntimeGraphDesc) -> Self {
        let mut nodes = HashMap::new();
        for (id, node_desc) in &desc.nodes {
            let node: Arc<Mutex<dyn RuntimeNode>> = match node_desc {
                RuntimeNodeDesc::FullscreenShader(fullscreen_shader_desc) => Arc::new(Mutex::new(
                    RtnFullscreenShader::new(ctx, fullscreen_shader_desc),
                )),
                RuntimeNodeDesc::LoadImage(load_image_desc) => {
                    Arc::new(Mutex::new(RtnLoadImage::new(load_image_desc)))
                }
                RuntimeNodeDesc::Transparent => Arc::new(Mutex::new(RtnTransparent)),
            };
            nodes.insert(id.clone(), node);
        }
        Self { nodes }
    }

    pub fn get(&self, id: &RuntimeNodeId) -> Option<Arc<Mutex<dyn RuntimeNode>>> {
        self.nodes.get(id).map(|e| e.clone())
    }
}
