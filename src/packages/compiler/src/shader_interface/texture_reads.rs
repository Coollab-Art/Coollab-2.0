use runtime::operations::wgpu;
use slots::Accepts;
use utils::{Result, internal_error};

/// How a pass's shader reads a texture it samples: what the compiler
/// converts an image bound there to (`254-Encodings as Contracts.md`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextureRead {
    /// A colour, in one of these encodings: one arriving in another is
    /// converted to the first.
    Color(Accepts),
    /// Numbers read as they are stored, never converted: a normal map, a
    /// lookup table, a G-buffer channel, an audio spectrum.
    // TODO(Color) a data image is labelled with a colour encoding it does not
    // hold (a normal map decoded from a PNG reads as sRGB): an encoding kind
    // of its own would let it declare what it accepts too.
    Data,
}

/// What each texture a shader samples reads, declared by whoever builds the
/// pass: there is no default, so a shader sampling a texture nobody declared
/// fails to compile rather than reading whatever arrives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextureReads {
    /// One read for every texture the shader samples: what its language
    /// says of all of them (an ISF reads display values).
    All(TextureRead),
    /// By binding name.
    ByName(Vec<(String, TextureRead)>),
}

impl TextureReads {
    /// For a shader sampling no texture.
    pub const NONE: TextureReads = TextureReads::ByName(Vec::new());

    /// The read declared for the sampled texture `name`, which errs when
    /// none is.
    pub(crate) fn of(&self, name: &str) -> Result<&TextureRead> {
        match self {
            TextureReads::All(read) => Ok(read),
            TextureReads::ByName(reads) => reads
                .iter()
                .find_map(|(declared, read)| (declared == name).then_some(read))
                .ok_or_else(|| {
                    internal_error!(
                        "the shader samples the texture '{name}', but its pass declares no read for it"
                    )
                }),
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
                "a read is declared for '{name}', which is no texture the shader samples"
            )),
            None => Ok(()),
        }
    }
}

/// Whether a binding of type `ty` is a texture the shader samples, and so
/// declares a read (`TextureReads`): not a depth texture, nor a storage one.
pub(crate) fn is_sampled_texture(ty: &wgpu::BindingType) -> bool {
    matches!(
        ty,
        wgpu::BindingType::Texture { sample_type, .. }
            if *sample_type != wgpu::TextureSampleType::Depth
    )
}
