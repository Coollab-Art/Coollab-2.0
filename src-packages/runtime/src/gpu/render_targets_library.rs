// use crate::prelude::*;

// pub struct RenderTargetDesc {
//     id: Uuid,
//     format: wgpu::TextureFormat,
// }

// #[derive(Default)]
// pub struct RenderTargetsLibrary {
//     render_targets: HashMap<Uuid, wgpu::Texture>,
// }

// impl RenderTargetsLibrary {
//     pub fn get(&self, id: impl AsRef<Uuid>) -> Option<wgpu::Texture> {
//         self.render_targets
//             .get(id.as_ref())
//             .map(|texture_handle| texture_handle.clone())
//     }

//     pub fn push(&mut self, desc: RenderTargetDesc) {
//         self.render_targets.insert(desc.id, v)
//     }
// }
