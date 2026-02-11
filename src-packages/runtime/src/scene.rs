use crate::{variables::Blackboard, wgpu_context::WgpuContext};

// ----------------
// Desc
// ----------------

// pub trait SceneDesc {
//     fn make_scene() -> impl Scene;
// }

// ----------------
// Runtime
// ----------------

pub trait Scene: Send + Sync {
    fn on_frame_begin(&mut self, blackboard: &mut Blackboard); // TODO Maybe we should have before_render() and after_render() instead of update(). And if a scene wants to have an update rate independent of the rendering, then it just schedules its own tokio task. NB: render might be called multiple times in the same frame e.g. if we have several outputs for the same scene. But before/after_render will only be called once per frame
    fn on_frame_end(&mut self, blackboard: &mut Blackboard);
    fn render(
        &mut self, // mut because we render to an internal texture
        encoder: &mut wgpu::CommandEncoder,
        ctx: &WgpuContext,
        blackboard: &Blackboard,
        runtime_internal_variables: &Blackboard,
        w: u32,
        h: u32,
    );
    fn get_output_texture_view(&self) -> wgpu::TextureView; // TODO should maybe return an enum, because some scenes prefer to directly inject code into a shader instead of rendering to a texture (e.g. a solid color background)
}
