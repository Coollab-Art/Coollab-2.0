//! How a foreign shader (ISF, Shadertoy) reads an image its host binds: what
//! it accepts of it, the texture and sampler it is declared as, and its bare
//! name in the shader's code made the `sampler2D` those two combine into.

use crate::ast;
use crate::{InitializerScope, rewrite_unshadowed_variables};
use slots::{
    AcceptedEncodings, AcceptedRange, AlphaEncoding, AlphaRemoval, ColorAccepts, ColorParts,
    ColorRange, Encoding, Format, InputSlotContract, LeafType, Part, ProducedEncoding,
    RadianceToColor, RequiredFormat, SlotId, Stored, Transfer,
};
use utils::Result;

/// What a foreign shader reads raw from a texture, as its host (VVISF-GL,
/// WebGL) uploads an image: a `Color` in sRGB with straight alpha, an
/// overshoot kept in a float format ([`foreign_image_format`]). Each is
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

/// The formats a foreign shader samples an image in, as its host uploads one:
/// 8 or 16-bit unorm, half or full floats.
pub fn foreign_image_format() -> RequiredFormat {
    RequiredFormat::AnyOf(vec![
        Format::UNORM8,
        Format::UNORM16,
        Format::F16,
        Format::F32,
    ])
}

/// An input `id` of a foreign shader reading an image as its host uploads one
/// ([`foreign_image_accepts`], in [`foreign_image_format`]).
pub fn foreign_image_input(id: SlotId) -> InputSlotContract {
    let mut contract = InputSlotContract::new(id, LeafType::COLOR_IMAGE, foreign_image_accepts());
    if let Some(leaf) = contract.leaf_mut() {
        leaf.format = Some(foreign_image_format());
    }
    contract
}

/// What a foreign shader writes into a target of `format`, by its host's
/// convention: display colour, sRGB with straight alpha, past 1 in a float
/// format, in [0, 1] in a unorm one.
pub fn foreign_color_convention(format: Format) -> Result<Stored> {
    let range = if format.is_float() {
        ColorRange::Overshoot
    } else {
        ColorRange::InRange
    };
    let encoding = Encoding::Color {
        transfer: Transfer::Srgb,
        alpha: AlphaEncoding::Straight,
        range,
    };
    Stored::new(encoding, format)
}

/// What a foreign shader renders into when nothing says otherwise, its
/// encoding and, where fixed, its format: 8 bits for a generator, which reads
/// no image, as its host renders ([`foreign_generator_target`]); else the
/// join of what the images `image_slots` received (`ProducedEncoding::Join`),
/// as they arrive, which the pass rendering it targets
/// (`compiler::gpu_helpers::ColorTarget::join_of`).
pub fn foreign_output_produces(
    image_slots: Vec<SlotId>,
) -> Result<(ProducedEncoding, Option<Format>)> {
    Ok(if image_slots.is_empty() {
        let target = foreign_generator_target()?;
        (
            ProducedEncoding::Fixed(target.encoding()),
            Some(target.format()),
        )
    } else {
        (ProducedEncoding::Join(image_slots), None)
    })
}

/// What a foreign generator renders into ([`foreign_output_produces`]): 8-bit
/// display colour, as its host renders.
pub fn foreign_generator_target() -> Result<Stored> {
    foreign_color_convention(Format::UNORM8)
}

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
