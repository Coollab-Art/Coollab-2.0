use super::CpuImage;
use crate::prelude::*;
use image::GenericImageView;
use slots::prelude::Value;

/// `cpu`'s pixels uploaded into level 0 of a `format` texture of `spec`.
pub(super) fn upload_cpu_pixels(
    ctx: &mut FrameContext<'_>,
    cpu: &CpuImage,
    format: wgpu::TextureFormat,
    spec: fn(ImageSize, wgpu::TextureFormat) -> TextureSpec,
) -> Result<PooledTexture> {
    let (width, height) = cpu.0.dimensions();
    let texture = ctx.acquire_texture(&spec(ImageSize::new_clamped(width, height), format))?;
    write_cpu_pixels(ctx, &texture, cpu, format)?;
    Ok(texture)
}

/// The four channels a texel of `encoding` holding `value` stores, before
/// its format narrows them: a direction mapped into [0, 1] where its storage
/// is, a number in the first channel, a `Radiance` as it is.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a texel holds f32 at most: its format narrows it further"
)]
pub(super) fn stored_texel(value: &Value, encoding: &Encoding) -> Result<[f32; 4]> {
    use slots::DirectionStorage;
    use slots::prelude::{
        Direction3DValue, NumberValue, OpacityValue, PercentageValue, RadianceValue, Vector4Value,
    };
    Ok(match (value, encoding) {
        (
            Value::Direction3D(Direction3DValue(direction)),
            Encoding::Direction3D { storage, .. },
        ) => {
            let direction = direction.as_vec3();
            let stored = match storage {
                DirectionStorage::Float(_) => direction,
                DirectionStorage::Mapped(_) => direction * 0.5 + 0.5,
            };
            [stored.x, stored.y, stored.z, 1.]
        }
        (Value::Percentage(PercentageValue(number)), Encoding::Percentage(_))
        | (Value::Opacity(OpacityValue(number)), Encoding::Opacity(_))
        | (Value::Number(NumberValue(number)), Encoding::Number(_)) => [*number as f32, 0., 0., 1.],
        (Value::Vector4(Vector4Value(vector)), Encoding::Vector4(_)) => vector.as_vec4().to_array(),
        // Linear, as `Radiance` always is; the alpha straight, as a value
        // holds it.
        (
            Value::Radiance(RadianceValue { r, g, b, a }),
            Encoding::Radiance {
                alpha: AlphaEncoding::Straight,
                ..
            },
        ) => [*r, *g, *b, *a],
        (value, encoding) => {
            return Err(unsupported_error!(
                "a flat image of {value:?} stored as {encoding:?}"
            ));
        }
    })
}

/// Uploads `cpu` into mip 0 of `texture`, a `format` texture of its size.
pub(super) fn write_cpu_pixels(
    ctx: &mut FrameContext<'_>,
    texture: &wgpu::Texture,
    cpu: &CpuImage,
    format: wgpu::TextureFormat,
) -> Result<()> {
    let image: &image::DynamicImage = cpu.0.as_ref();
    let (width, height) = image.dimensions();
    let size = ImageSize::new_clamped(width, height);
    let mut write = |rows: &[u8], bytes_per_pixel: u32| {
        ctx.frame
            .write_texture(texture, rows, bytes_per_pixel * size.width(), size)
    };
    // Borrowed when the image already is in the texture's layout, converted
    // otherwise.
    match format {
        wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb => match image {
            image::DynamicImage::ImageRgba8(rgba) => write(rgba.as_raw(), 4),
            _ => write(image.to_rgba8().as_raw(), 4),
        },
        wgpu::TextureFormat::Rgba16Float => {
            let halves: Vec<half::f16> = match image {
                // Straight from 16 bits, with no 32-bit copy in between.
                image::DynamicImage::ImageRgba16(rgba) => rgba
                    .as_raw()
                    .iter()
                    .map(|&value| half::f16::from_f32(f32::from(value) / f32::from(u16::MAX)))
                    .collect(),
                _ => image
                    .to_rgba32f()
                    .as_raw()
                    .iter()
                    .map(|&value| half::f16::from_f32(value))
                    .collect(),
            };
            write(bytemuck::cast_slice(&halves), 8)
        }
        wgpu::TextureFormat::Rgba32Float => match image {
            image::DynamicImage::ImageRgba32F(rgba) => {
                write(bytemuck::cast_slice(rgba.as_raw()), 16)
            }
            _ => write(bytemuck::cast_slice(image.to_rgba32f().as_raw()), 16),
        },
        // A one-channel texture keeps the image's first channel: what an
        // occlusion map stores in its red.
        wgpu::TextureFormat::R8Unorm => match image {
            image::DynamicImage::ImageLuma8(luma) => write(luma.as_raw(), 1),
            _ => {
                let reds: Vec<u8> = image
                    .to_rgba8()
                    .as_raw()
                    .iter()
                    .step_by(4)
                    .copied()
                    .collect();
                write(&reds, 1)
            }
        },
        wgpu::TextureFormat::R16Float => {
            let reds: Vec<half::f16> = image
                .to_rgba32f()
                .as_raw()
                .iter()
                .step_by(4)
                .map(|&value| half::f16::from_f32(value))
                .collect();
            write(bytemuck::cast_slice(&reds), 2)
        }
        wgpu::TextureFormat::R32Float => {
            let reds: Vec<f32> = image
                .to_rgba32f()
                .as_raw()
                .iter()
                .step_by(4)
                .copied()
                .collect();
            write(bytemuck::cast_slice(&reds), 4)
        }
        _ => Err(unsupported_error!(
            "the texture format {format:?} cannot be converted from the CPU to the GPU yet"
        )),
    }
}

/// The texture of a mipmapped image of `size`: every level down to 1x1, and
/// what making them by rendering and copying into level 0 need.
pub(super) fn mipmapped_spec(size: ImageSize, format: wgpu::TextureFormat) -> TextureSpec {
    TextureSpec {
        size,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC,
        mip_level_count: max_mip_levels(size),
    }
}

/// The texture CPU pixels of `size` are uploaded into.
pub(crate) fn upload_spec(size: ImageSize, format: wgpu::TextureFormat) -> TextureSpec {
    TextureSpec {
        size,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            // A pass writing a copy of the upload copies it, rather than blitting it.
            | wgpu::TextureUsages::COPY_SRC,
        mip_level_count: 1,
    }
}
