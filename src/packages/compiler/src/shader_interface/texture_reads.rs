use runtime::operations::wgpu;
use slots::{AcceptedEncodings, SampleType, StorageFormats, StorageRequirement};
use utils::{Result, internal_error};

/// What each texture a shader samples accepts, best first, of its own type -
/// a colour in some spaces, directions, numbers: what the compiler converts
/// an image bound there to (`254-Encodings as Contracts.md`). Declared by
/// whoever builds the pass, with no default, so a shader sampling a texture
/// nobody declared fails to compile rather than reading whatever arrives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextureReads {
    /// What every texture the shader samples accepts: what its language says
    /// of all of them (an ISF reads display values).
    All(AcceptedEncodings),
    /// By binding name.
    ByName(Vec<(String, AcceptedEncodings)>),
}

impl TextureReads {
    /// For a shader sampling no texture.
    pub const NONE: TextureReads = TextureReads::ByName(Vec::new());

    /// What the sampled texture `name` accepts, which errs when nothing is
    /// declared for it.
    pub(crate) fn of(&self, name: &str) -> Result<&AcceptedEncodings> {
        match self {
            TextureReads::All(accepts) => Ok(accepts),
            TextureReads::ByName(reads) => reads
                .iter()
                .find_map(|(declared, accepts)| (declared == name).then_some(accepts))
                .ok_or_else(|| {
                    internal_error!(
                        "the shader samples the texture '{name}', but its pass declares nothing it accepts there"
                    )
                }),
        }
    }

    /// It and `other`, the reads of the textures another part of the shader samples. An internal
    /// error where one says what every texture accepts and the other says otherwise for some.
    pub(crate) fn joined(self, other: TextureReads) -> Result<TextureReads> {
        match (self, other) {
            (TextureReads::ByName(mut reads), TextureReads::ByName(others)) => {
                reads.extend(others);
                Ok(TextureReads::ByName(reads))
            }
            (TextureReads::All(all), TextureReads::ByName(named))
            | (TextureReads::ByName(named), TextureReads::All(all))
                if named.iter().all(|(_, accepts)| *accepts == all) =>
            {
                Ok(TextureReads::All(all))
            }
            (TextureReads::All(all), TextureReads::All(other)) if all == other => {
                Ok(TextureReads::All(all))
            }
            (TextureReads::All(_) | TextureReads::ByName(_), _) => Err(internal_error!(
                "two parts of a shader disagree on what every texture it samples accepts"
            )),
        }
    }

    /// Errs on a name declared that is no texture the shader samples among
    /// `sampled`: a stale declaration.
    pub(crate) fn verify_names(&self, sampled: &[&str]) -> Result<()> {
        let TextureReads::ByName(reads) = self else {
            return Ok(());
        };
        match reads
            .iter()
            .find(|(name, _)| !sampled.contains(&name.as_str()))
        {
            Some((name, _)) => Err(internal_error!(
                "what '{name}' accepts is declared, but it is no texture the shader samples"
            )),
            None => Ok(()),
        }
    }
}

/// Whether a binding of type `ty` is a texture the shader samples, and so
/// declares what it accepts (`TextureReads`): not a depth texture, nor a
/// storage one.
pub(crate) fn is_sampled_texture(ty: &wgpu::BindingType) -> bool {
    matches!(
        ty,
        wgpu::BindingType::Texture { sample_type, .. }
            if *sample_type != wgpu::TextureSampleType::Depth
    )
}

/// What a texture binding of type `ty` stores what it reads in, as the shader declares it
/// (`texture_2d<f32>`, `texture_2d<u32>`), a function wired into it baked at its native
/// resolution; `None` for any other binding.
pub(crate) fn sampled_storage(ty: &wgpu::BindingType) -> Option<StorageRequirement> {
    let wgpu::BindingType::Texture { sample_type, .. } = ty else {
        return None;
    };
    let sample_type = match sample_type {
        wgpu::TextureSampleType::Float { filterable } => SampleType::Float {
            filterable: *filterable,
        },
        wgpu::TextureSampleType::Sint => SampleType::Sint,
        wgpu::TextureSampleType::Uint => SampleType::Uint,
        wgpu::TextureSampleType::Depth => SampleType::Depth,
    };
    Some(StorageRequirement::native(StorageFormats::Sampled(
        sample_type,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shader_interface::reflect_bind_group_layouts;
    use slots::Format;

    /// The storage of each texture binding of `wgsl`, by name.
    fn storages(wgsl: &str) -> Vec<(String, StorageRequirement)> {
        let module = naga::front::wgsl::parse_str(wgsl).unwrap();
        let layouts =
            reflect_bind_group_layouts(&[(&module, wgpu::ShaderStages::FRAGMENT)]).unwrap();
        (layouts.iter().flat_map(|layout| &layout.entries))
            .filter_map(|entry| Some((entry.name.clone(), sampled_storage(&entry.entry.ty)?)))
            .collect()
    }

    /// A `texture_2d<f32>` read through a filtering sampler stores floats and fractions, never an
    /// integer; a `texture_2d<u32>` unsigned integers only.
    #[test]
    fn a_sampled_requirement_is_reflected_from_its_binding() {
        let storages = storages(
            r"
@group(0) @binding(0) var colors: texture_2d<f32>;
@group(0) @binding(1) var colors_sampler: sampler;
@group(0) @binding(2) var ids: texture_2d<u32>;
@fragment
fn main(@builtin(position) pixel: vec4f) -> @location(0) vec4f {
    let id = textureLoad(ids, vec2i(pixel.xy), 0).x;
    return textureSample(colors, colors_sampler, pixel.xy) + f32(id);
}
",
        );
        let of = |name: &str| {
            (storages.iter())
                .find(|(binding, _)| binding == name)
                .map(|(_, storage)| storage.formats.clone())
                .unwrap()
        };
        let colors = of("colors");
        assert!(colors.allows(&Format::F16) && colors.allows(&Format::UNORM8));
        assert!(!colors.allows(&Format::U32) && !colors.allows(&Format::I32));
        let ids = of("ids");
        assert!(ids.allows(&Format::U32) && !ids.allows(&Format::F16));
    }
}
