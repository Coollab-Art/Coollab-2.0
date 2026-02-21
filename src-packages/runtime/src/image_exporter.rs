use crate::gpu::texture_blitter::TextureBlitter;
use crate::prelude::*;

#[derive(Default)]
pub struct ImageExporter {
    texture: Option<wgpu::Texture>,
    buffer: Option<wgpu::Buffer>,
    blitter: Option<TextureBlitter>,
}

pub enum ImageExtension {
    PNG,
}

pub struct ImageFormat {
    pub width: u32,
    pub height: u32,
    pub extension: ImageExtension,
}

impl ImageExporter {
    pub fn export(
        // TODO should just receive a RuntimeGraph (or a Runtime, with the right Time set, etc.) and ask it to produce a CpuImage. Or receive the CpuImage directly
        &mut self,
        ctx: &WgpuContext,
        format: ImageFormat,
        output_texture_view: wgpu::TextureView,
        path: impl AsRef<Path>,
    ) {
        // Render
        // let output_texture_view = do_render(&mut encoder);
        // Copy to our texture to make sure it's in the right format
        self.resize_texture_ifn(ctx, &format);
        let texture = self.texture.as_ref().unwrap(); // unwrap() is safe because resize_texture_ifn guarantees to fill the texture
        if self.blitter.is_none() {
            self.blitter = Some(TextureBlitter::new(&ctx.device, texture.format()));
        }
        let mut encoder = ctx
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("ImageExporter"),
            });
        self.blitter.as_ref().unwrap().blit(
            &ctx.device,
            &mut encoder,
            &output_texture_view,
            &texture.create_view(&Default::default()),
            None,
        );
        // Copy to the buffer to get the pixels on the CPU
        let bytes_per_pixel = 4u32; // RGBA8
        let unpadded_bytes_per_row = format.width * bytes_per_pixel;
        let padded_bytes_per_row = unpadded_bytes_per_row.div_ceil(256) * 256;
        let buffer_size = padded_bytes_per_row as u64 * format.height as u64;

        if self.buffer.is_none() || self.buffer.as_ref().unwrap().size() != buffer_size {
            self.buffer = Some(ctx.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("ImageExporter buffer"),
                size: buffer_size,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }));
        }
        let buffer = self.buffer.as_ref().unwrap();

        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bytes_per_row),
                    rows_per_image: Some(format.height),
                },
            },
            wgpu::Extent3d {
                width: format.width,
                height: format.height,
                depth_or_array_layers: 1,
            },
        );

        ctx.queue.submit([encoder.finish()]);

        let buffer_slice = buffer.slice(..);

        buffer_slice.map_async(wgpu::MapMode::Read, |_result| {
            // TODO print potential error in `result``

            // In this case we know exactly when the mapping will be finished,
            // so we don't need to do anything in the callback.
        });

        // TODO Wait for the GPU to finish working on the submitted work. This doesn't work on WebGPU, so we would need
        // to rely on the callback to know when the buffer is mapped. (Or maybe we just disable exporting images in the Web version?)
        ctx.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();

        // We can now read the data from the buffer.
        let data = buffer_slice.get_mapped_range();
        // Remove padding
        let mut pixels = Vec::with_capacity((format.width * format.height * 4) as usize);
        for chunk in data.chunks(padded_bytes_per_row as usize) {
            pixels.extend_from_slice(&chunk[..unpadded_bytes_per_row as usize]);
        }

        drop(data);

        buffer.unmap();

        // Write PNG
        let image =
            image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(format.width, format.height, pixels)
                .unwrap();

        image.save(path).unwrap();
    }

    fn resize_texture_ifn(&mut self, ctx: &WgpuContext, format: &ImageFormat) {
        if let Some(texture) = &self.texture
            && texture.width() == format.width
            && texture.height() == format.height
        {
            return;
        }
        self.texture = Some(ctx.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ImageExporter texture"),
            size: wgpu::Extent3d {
                width: format.width,
                height: format.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Uint, // No need for Rgba8Unorm since we will never need to read the texture as float in a shader
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        }));
    }
}
