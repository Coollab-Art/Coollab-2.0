//! The fullscreen pass every HirNode drawing a ValueFunction into an image of the render size
//! expands into - `HirBake`, `HirPlot`, `HirRamp` - each writing only its entry point.

use super::function_shader::{
    FOOTPRINT_VARIABLE, FunctionShader, ImageFilter, LeafBinding, LeafBindingKind, UNIFORM_STRUCT,
    UNIFORM_VARIABLE, linear_sampler,
};
use super::{HirFullscreenPass, HirInitialColorAttachment, TextureReads, UniformFields};
use crate::ir::*;
use crate::pin::*;
use crate::wgsl_composer::WrittenNames;
use runtime::operations::prelude::{DtyImageSize, DtyVector2};
use runtime::texture_format_of;
use slots::Encoding;
use slots::prelude::ColorValue;
use utils::Result;

/// The uniform fields holding the image's size, in pixels.
const WIDTH_FIELD: &str = "width_in_pixels";
const HEIGHT_FIELD: &str = "height_in_pixels";

/// A fullscreen pass writing, at each pixel of an image of the render size, what the entry point
/// [`Self::add_to`] is given computes of the ValueFunction wired into `function`, its leaves bound
/// as [`FunctionShader::own_bindings`] says.
pub(super) struct FunctionPass<'a> {
    pub(super) function: &'a InputPin<TypedAtConstruction>,
    pub(super) function_type: &'a ValueFunctionType,
    /// What the image holds: the entry point's output.
    pub(super) encoding: Encoding,
    pub(super) render_size: &'a InputPin<DtyImageSize>,
    /// The `vec2f` uniform fields the entry point reads besides the image's size, each by the name
    /// [`EntryNames::field`] takes, and the pin feeding it.
    pub(super) vector_fields: Vec<(&'static str, &'a InputPin<DtyVector2>)>,
    pub(super) label: String,
}

/// What an entry point of a [`FunctionPass`] reads, as its shader writes them.
pub(super) struct EntryNames<'a> {
    pub(super) written: &'a WrittenNames<'a>,
    /// The image's size in pixels, a `vec2f` expression.
    pub(super) size: String,
    /// The function computing the ValueFunction.
    pub(super) root: &'a str,
}

impl EntryNames<'_> {
    /// The expression reading the uniform field `name`, one of [`FunctionPass::vector_fields`].
    pub(super) fn field(&self, name: &str) -> Result<String> {
        Ok(format!(
            "{}.{}",
            self.written.prelude_item(UNIFORM_VARIABLE)?,
            self.written.prelude_member(UNIFORM_STRUCT, name)?
        ))
    }

    /// The variable the entry point sets the footprint of its evaluation in.
    pub(super) fn footprint(&self) -> Result<&str> {
        self.written.prelude_item(FOOTPRINT_VARIABLE)
    }
}

impl FunctionPass<'_> {
    /// Adds the pass to `graph`, its entry point the fragment stage `entry` writes; returns its
    /// image.
    pub(super) fn add_to(
        self,
        graph: &mut IrGraph,
        entry: impl FnOnce(&EntryNames) -> Result<String>,
    ) -> Result<OutputPin<TypedAtConstruction>> {
        let FunctionPass {
            function,
            function_type,
            encoding,
            render_size,
            vector_fields,
            label,
        } = self;
        let render_size = render_size.require_producer()?;
        let function = FunctionShader::of(graph, function, function_type, ImageFilter::default())?;
        let composed = {
            let mut fields = vec![(WIDTH_FIELD, "f32"), (HEIGHT_FIELD, "f32")];
            fields.extend(vector_fields.iter().map(|(name, _)| (*name, "vec2f")));
            function.compose(&fields, |written, root| {
                let inputs = written.prelude_item(UNIFORM_VARIABLE)?;
                let width = written.prelude_member(UNIFORM_STRUCT, WIDTH_FIELD)?;
                let height = written.prelude_member(UNIFORM_STRUCT, HEIGHT_FIELD)?;
                entry(&EntryNames {
                    written,
                    size: format!("vec2f({inputs}.{width}, {inputs}.{height})"),
                    root,
                })
            })?
        };
        let size = {
            let mut size = HirSplitImageSize::new();
            size.size.connect(render_size);
            graph.add_node(size)
        };
        let color_attachment = {
            let mut attachment = HirInitialColorAttachment::new(encoding)?;
            attachment.size.connect(render_size);
            attachment
                .clear_color
                .connect(graph.add_node(HirConstant::new(ColorValue::TRANSPARENT)));
            graph.add_node(attachment)?
        };
        let bindings = function.own_bindings();
        // The pass's pins are named after the fields and bindings as the shader writes them.
        let field = |prelude_name: &str| composed.member(UNIFORM_STRUCT, prelude_name);
        let reads = (bindings.iter())
            .filter_map(|binding| match binding.kind {
                LeafBindingKind::Texture(accepts) => Some((binding.name.as_str(), accepts)),
                LeafBindingKind::Field { .. } | LeafBindingKind::Sampler | LeafBindingKind::Rows => {
                    None
                }
            })
            .map(|(name, accepts)| Ok((composed.binding(name)?.to_owned(), accepts.clone())))
            .collect::<Result<Vec<_>>>()?;
        let mut pass = HirFullscreenPass::new(
            &composed.wgsl,
            texture_format_of(&encoding)?,
            TextureReads::ByName(reads),
        )?;
        pass.label = Some(label);
        pass.color_attachment.connect(color_attachment);
        pass.input_pin(field(WIDTH_FIELD)?)?.connect(size.width)?;
        pass.input_pin(field(HEIGHT_FIELD)?)?.connect(size.height)?;
        for (name, pin) in vector_fields {
            (pass.input_pin(field(name)?)?).connect(pin.require_producer()?.into_output_pin())?;
        }
        for LeafBinding { name, leaf, kind } in bindings {
            match kind {
                LeafBindingKind::Field { takes, encoding } => {
                    let field = field(&name)?;
                    pass.declare_uniform_field_taking(field, takes, *encoding, None)?;
                    pass.input_pin(field)?.connect(leaf.producer.clone())?;
                }
                LeafBindingKind::Texture(_) | LeafBindingKind::Rows => {
                    pass.input_pin(composed.binding(&name)?)?
                        .connect(leaf.producer.clone())?;
                }
                LeafBindingKind::Sampler => {
                    pass.input_pin(composed.binding(&name)?)?
                        .connect(graph.add_node(linear_sampler()))?;
                }
            }
        }
        graph.add_node(pass)
    }
}
