use crate::gpu::ping_pong_texture::PingPongTexture;
use crate::prelude::*;

/// One materialized `ResourceDesc`: a resource shared between graph nodes
/// across frames (currently only persistent ping-pong textures).
#[derive(Debug)]
pub enum Resource {
    PingPongTexture(PingPongTexture),
}

/// All persistent resources owned by a `RuntimeGraph`. Built from
/// `RuntimeGraphDesc::resources`; each node refers to a resource by
/// `ResourceIndex`.
#[derive(Debug, Default)]
pub struct ResourceStore {
    resources: Vec<Resource>,
}

impl ResourceStore {
    pub fn new(descs: &[ResourceDesc]) -> Self {
        let resources = descs
            .iter()
            .map(|desc| match desc {
                ResourceDesc::PingPongTexture(ping_pong_desc) => {
                    Resource::PingPongTexture(PingPongTexture::new(ping_pong_desc.format))
                }
            })
            .collect();
        Self { resources }
    }

    pub fn ping_pong(&self, index: &ResourceIndex) -> Result<&PingPongTexture> {
        match self
            .resources
            .get(index.0)
            .ok_or_else(|| format!("Resource {index:?} not found"))?
        {
            Resource::PingPongTexture(pp) => Ok(pp),
        }
    }

    pub fn ping_pong_mut(&mut self, index: &ResourceIndex) -> Result<&mut PingPongTexture> {
        match self
            .resources
            .get_mut(index.0)
            .ok_or_else(|| format!("Resource {index:?} not found"))?
        {
            Resource::PingPongTexture(pp) => Ok(pp),
        }
    }

    pub fn resource_version(&self, index: &ResourceIndex) -> Result<u64> {
        match self
            .resources
            .get(index.0)
            .ok_or_else(|| format!("Resource {index:?} not found"))?
        {
            Resource::PingPongTexture(pp) => Ok(pp.version()),
        }
    }
}
