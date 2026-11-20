use super::{
    TextureRequirement, renders_as_float, samples_as_float, with_render_usage_where_supported,
};
use crate::counters::Counter;
use crate::prelude::*;

/// `source` copied on the GPU into a fresh single-level texture `required`
/// allows, which a consuming op can write while the original stays intact.
/// Errs on a conversion the blitter cannot do.
pub(super) fn copied(
    source: &PooledTexture,
    required: TextureRequirement,
    ctx: &mut FrameContext<'_>,
) -> Result<PooledTexture> {
    let features = ctx.gpu.device.features();
    if !can_copy_directly(source, required.format) {
        verify_blittable(source.format(), required.format, features)?;
    }
    let destination = ctx.acquire_texture(&writable_spec(source.spec(), required, features))?;
    copy_level_zero(source, &destination, ctx)?;
    Ok(destination)
}

/// Whether `copy_texture_to_texture` can copy it into `format`: the formats
/// match and it allows it (`COPY_SRC`); otherwise a blit render pass
/// converts. Depth sources always allow it - see `OpUninitializedDepth` -
/// since depth formats can't blit.
fn can_copy_directly(source: &PooledTexture, format: wgpu::TextureFormat) -> bool {
    source.format() == format && source.usage().contains(wgpu::TextureUsages::COPY_SRC)
}

/// Level 0 of `source` copied into level 0 of `destination`, which has the
/// same size.
pub(super) fn copy_level_zero(
    source: &PooledTexture,
    destination: &PooledTexture,
    ctx: &mut FrameContext<'_>,
) -> Result<()> {
    ctx.frame.count(Counter::TextureCopies);
    if can_copy_directly(source, destination.format()) {
        ctx.frame.encoder().copy_texture_to_texture(
            source.as_image_copy(),
            destination.as_image_copy(),
            source.size(),
        );
    } else {
        ctx.blit(
            source.whole_view(),
            destination,
            BlitSettings::exact_copy(source.spec().size),
        )?;
    }
    Ok(())
}

/// The blitter samples its source as float and writes `vec4f` into its
/// destination by rendering, so a depth or integer format on either side, or a
/// destination that cannot be rendered to, is refused before anything is
/// allocated or built.
fn verify_blittable(
    source: wgpu::TextureFormat,
    destination: wgpu::TextureFormat,
    features: wgpu::Features,
) -> Result<()> {
    if source.is_depth_stencil_format() || destination.is_depth_stencil_format() {
        return Err(unsupported_error!(
            "a {source:?} depth image cannot be converted to {destination:?}"
        ));
    }
    if !samples_as_float(source) || !renders_as_float(destination, features) {
        return Err(unsupported_error!(
            "a {source:?} image cannot be converted to {destination:?}: we only convert between float formats we can render to"
        ));
    }
    Ok(())
}

/// A single-level texture of `spec`'s size that `required` allows, plus the
/// usages a copy into it and a blit need where its format allows them
/// (`with_render_usage_where_supported`). In `spec`'s format it keeps `spec`'s usages;
/// in another, only those every image has, since the source's may not be
/// supported by the new format.
pub(super) fn writable_spec(
    spec: TextureSpec,
    required: TextureRequirement,
    features: wgpu::Features,
) -> TextureSpec {
    let kept_usage = if spec.format == required.format {
        spec.usage
    } else {
        wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC
    };
    with_render_usage_where_supported(
        TextureSpec {
            format: required.format,
            usage: kept_usage | required.usage | wgpu::TextureUsages::COPY_DST,
            mip_level_count: 1,
            ..spec
        },
        features,
    )
}
