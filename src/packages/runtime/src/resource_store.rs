use crate::gpu::ping_pong_texture::PingPongTexture;
use crate::prelude::*;

#[derive(Debug)]
pub enum Resource {
    PingPongTexture(PingPongTexture),
}

#[derive(Debug, Default)]
pub struct ResourceStore {
    resources: HashMap<ResourceId, Resource>,
}

impl ResourceStore {
    pub fn new(descs: &[(ResourceId, ResourceDesc)]) -> Self {
        let resources = descs
            .iter()
            .map(|(id, desc)| {
                let resource = match desc {
                    ResourceDesc::PingPongTexture(ping_pong_desc) => {
                        Resource::PingPongTexture(PingPongTexture::new(ping_pong_desc.format))
                    }
                };
                (id.clone(), resource)
            })
            .collect();
        Self { resources }
    }

    pub fn ping_pong(&self, id: &ResourceId) -> Result<&PingPongTexture> {
        match self
            .resources
            .get(id)
            .ok_or_else(|| format!("Resource {id:?} not found"))?
        {
            Resource::PingPongTexture(pp) => Ok(pp),
        }
    }

    pub fn ping_pong_mut(&mut self, id: &ResourceId) -> Result<&mut PingPongTexture> {
        match self
            .resources
            .get_mut(id)
            .ok_or_else(|| format!("Resource {id:?} not found"))?
        {
            Resource::PingPongTexture(pp) => Ok(pp),
        }
    }

    pub fn resource_version(&self, id: &ResourceId) -> Result<u64> {
        match self
            .resources
            .get(id)
            .ok_or_else(|| format!("Resource {id:?} not found"))?
        {
            Resource::PingPongTexture(pp) => Ok(pp.version()),
        }
    }
}
