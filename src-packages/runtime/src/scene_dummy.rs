use crate::{scene::Scene, variables::Blackboard, wgpu_context::WgpuContext};

// ----------------
// Desc
// ----------------

#[derive(Default)]
pub struct DummySceneDesc;

// ----------------
// Runtime
// ----------------

#[derive(Default)]
pub struct DummyScene {
    output_texture: Option<wgpu::Texture>,
}

impl Scene for DummyScene {
    fn on_frame_begin(&mut self, _blackboard: &mut Blackboard) {}
    fn on_frame_end(&mut self, _blackboard: &mut Blackboard) {}

    fn render(
        &mut self,
        _encoder: &mut wgpu::CommandEncoder,
        ctx: &WgpuContext,
        _blackboard: &Blackboard,
        _runtime_internal_variables: &Blackboard,
        _w: u32,
        _h: u32,
    ) {
        // Just need to ensure that the texture is created
        if self.output_texture.is_some() {
            return;
        }
        self.output_texture = Some(ctx.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Dummy output texture"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        }));

        ctx.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: self.output_texture.as_ref().unwrap(),
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &[0, 0, 0, 0],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
    }

    fn get_output_texture_view(&self) -> wgpu::TextureView {
        self.output_texture
            .as_ref()
            .unwrap()
            .create_view(&Default::default())
    }
}
