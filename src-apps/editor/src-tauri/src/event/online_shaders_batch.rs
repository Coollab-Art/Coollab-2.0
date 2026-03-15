use super::Event;
use crate::github_isf::ShaderSource;
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct OnlineShaderInfo {
    pub name: String,
    pub has_vertex_shader: bool,
    pub source: ShaderSource,
}

#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct OnlineShadersBatch {
    pub shaders: Vec<OnlineShaderInfo>,
}

impl Event for OnlineShadersBatch {
    fn event_id() -> &'static str {
        "online_shaders_batch"
    }
}

#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct OnlineShadersDone {
    pub has_more: bool,
}

impl Event for OnlineShadersDone {
    fn event_id() -> &'static str {
        "online_shaders_done"
    }
}
