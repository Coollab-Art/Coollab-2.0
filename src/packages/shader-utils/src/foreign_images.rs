//! How a foreign shader (ISF, Shadertoy) reads an image its host binds: what
//! it accepts of it, the texture and sampler it is declared as, and its bare
//! name in the shader's code made the `sampler2D` those two combine into.

use crate::ast;
use crate::{InitializerScope, rewrite_unshadowed_variables};
use slots::{
    AcceptedEncodings, AcceptedRange, AlphaEncoding, AlphaRemoval, Carrier, ColorAccepts,
    ColorParts, ColorRange, Encoding, Format, Held, InputSlotContract, LeafType, Part,
    ProducedEncoding, RadianceToColor, SampleType, SlotId, StorageFormats, StorageRequirement,
    Stored, Transfer,
};
use utils::{Result, ResultExt, internal_error};

/// What a foreign shader reads raw from a texture, as its host (VVISF-GL,
/// WebGL) uploads an image: a `Color` in sRGB with straight alpha, an
/// overshoot kept in a float format. Each is
/// sampled as it arrives, none converted to another's format, so a pass
/// reading them renders in their join
/// (`compiler::gpu_helpers::ColorTarget::join_of`). A `Radiance` image is
/// tonemapped first: these shaders were written for display-referred values.
pub fn foreign_image_accepts() -> AcceptedEncodings {
    AcceptedEncodings::Color(ColorAccepts {
        color: Some(ColorParts {
            transfers: Part::List(vec![Transfer::Srgb]),
            alphas: Part::List(vec![AlphaEncoding::Straight]),
            range: AcceptedRange::Overshoot,
        }),
        radiance: None,
        alpha_removal: AlphaRemoval::default(),
        radiance_to_color: RadianceToColor::default(),
    })
}

/// An input `id` of a foreign shader reading an image as its host uploads one
/// ([`foreign_image_accepts`]), sampled as the `sampler2D` its code declares: a function wired
/// into it is baked, at the render size.
pub fn foreign_image_input(id: SlotId) -> InputSlotContract {
    InputSlotContract::new(id, LeafType::COLOR_IMAGE, foreign_image_accepts()).with_storage(
        StorageRequirement::native(StorageFormats::Sampled(SampleType::Float {
            filterable: true,
        })),
    )
}

/// What a foreign shader reads of an image input read through its read functions
/// (`rewrite_image_reads`): a colour in sRGB with straight alpha, an overshoot kept, as its host
/// uploads one ([`foreign_image_accepts`]).
pub fn foreign_read_encoding() -> Encoding {
    Encoding::color(
        Transfer::Srgb,
        AlphaEncoding::Straight,
        ColorRange::Overshoot,
    )
}

/// An input `id` of a foreign shader reading an image through its read functions: the function
/// of a position wired into it ([`foreign_read_encoding`]) composed where the code reads it, an
/// image sampled there.
pub fn foreign_function_input(id: SlotId) -> InputSlotContract {
    let mut contract = InputSlotContract::new(
        id,
        LeafType::COLOR_IMAGE,
        AcceptedEncodings::only(foreign_read_encoding()),
    );
    for leaf in contract.leaves_mut() {
        leaf.carrier = Carrier::Code;
    }
    contract
}

/// What a foreign shader writes into a target of `format`, by its host's
/// convention: display colour, sRGB with straight alpha, in [0, 1] in a unorm
/// target, past 1 in a float one.
pub fn foreign_color_convention(format: Format) -> Result<Stored> {
    let range = match format {
        Format::UNORM8 | Format::UNORM16 => ColorRange::InRange,
        Format::F16 | Format::F32 => ColorRange::Overshoot,
        format => {
            return Err(internal_error!(
                "a foreign shader rendering into a target of {format}, which no host uses"
            ));
        }
    };
    let encoding = Encoding::color(Transfer::Srgb, AlphaEncoding::Straight, range);
    Stored::new(encoding, format).internal_context("a foreign shader's target")
}

/// What a foreign shader renders into when nothing says otherwise: 8-bit
/// display colour for a generator, which reads no image, as its host renders
/// ([`FOREIGN_GENERATOR_TARGET`]); else the join of what the images
/// `image_slots` received (`ProducedEncoding::Join`), as they arrive, which
/// the pass rendering it targets (`compiler::gpu_helpers::ColorTarget::join_of`).
pub fn foreign_output_produces(image_slots: Vec<SlotId>) -> ProducedEncoding {
    if image_slots.is_empty() {
        ProducedEncoding::Fixed(Held::Stored(FOREIGN_GENERATOR_TARGET))
    } else {
        ProducedEncoding::Join(image_slots)
    }
}

/// What a foreign generator renders into ([`foreign_output_produces`]): 8-bit
/// display colour, as its host renders.
pub const FOREIGN_GENERATOR_TARGET: Stored = Stored::SRGB_U8_STRAIGHT;

/// The name of the texture binding the image `image` is declared as.
pub fn texture_binding_name(image: &str) -> String {
    format!("{image}CoollabTexture")
}

/// The name of the sampler binding the image `image` is sampled through.
pub fn sampler_binding_name(image: &str) -> String {
    format!("{image}CoollabSampler")
}

/// The GLSL declaring the image `image` as a texture and a sampler of bind
/// group `group`, at the bindings given.
pub fn texture_2d_declarations(
    image: &str,
    group: u32,
    texture_binding: u32,
    sampler_binding: u32,
) -> String {
    let texture_name = texture_binding_name(image);
    let sampler_name = sampler_binding_name(image);
    format!(
        r"
layout(set = {group}, binding = {texture_binding}) uniform texture2D {texture_name};
layout(set = {group}, binding = {sampler_binding}) uniform sampler {sampler_name};"
    )
}

/// Makes each bare reference to one of `image_names` the `sampler2D` its
/// texture and sampler combine into, so it is sampled (`texture(iChannel0,
/// uv)`) or passed to a function taking a `sampler2D` as the host's image.
/// A local, parameter or global of the same name keeps its own meaning,
/// `initializer_scope` saying whether one is in scope in its own initializer.
/// See `41-Sampler Alias and Inline Y-Flip.md` and
/// `167-Sampler Alias Scope Resolution.md`.
pub fn alias_images_as_samplers(
    translation_unit: &mut ast::TranslationUnit,
    image_names: &[String],
    initializer_scope: InitializerScope,
) {
    if image_names.is_empty() {
        return;
    }
    rewrite_unshadowed_variables(translation_unit, initializer_scope, |name| {
        let image = image_names.iter().find(|image| image.as_str() == name)?;
        Some(ast::function_call(
            "sampler2D",
            vec![
                ast::variable(&texture_binding_name(image)),
                ast::variable(&sampler_binding_name(image)),
            ],
        ))
    });
}
