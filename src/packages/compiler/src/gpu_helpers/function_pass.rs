//! The fullscreen pass every HirNode drawing a ValueFunction into an image
//! expands into - `HirBake`, `HirPlot`, `HirRamp` - each writing only its entry point.

use super::function_shader::{
    FOOTPRINT_VARIABLE, FunctionShader, HEIGHT_FIELD, ImageFilter, LeafNames, UNIFORM_STRUCT,
    UNIFORM_VARIABLE, WIDTH_FIELD,
};
use super::{HirFullscreenPass, HirInitialColorAttachment};
use crate::ir::*;
use crate::pin::*;
use crate::wgsl_composer::WrittenNames;
use runtime::operations::prelude::{DtyImageSize, DtyVector2};
use slots::{Form, Format, Stored};
use utils::{OptionExt, Result};

/// A fullscreen pass writing, at each pixel of an image of `image_size`, what the entry point
/// [`Self::add_to`] is given computes of the ValueFunction wired into `function`, its leaves bound
/// as [`FunctionShader::bindings`] says of [`LeafNames::own`].
pub(super) struct FunctionPass<'a> {
    pub(super) function: &'a InputPin<TypedAtConstruction>,
    pub(super) function_type: &'a ValueFunctionType,
    /// What the image holds, the entry point's output, and how, as its caller chooses
    /// (`Stored::baked` for a bake).
    pub(super) stored: PassStored,
    /// The image's size, in pixels.
    pub(super) image_size: OutputPin<DtyImageSize>,
    /// The `vec2f` uniform fields the entry point reads besides the image's size, each by the name
    /// [`EntryNames::field`] takes, and what feeds it.
    pub(super) vector_fields: Vec<(&'static str, OutputPin<DtyVector2>)>,
    pub(super) label: String,
}

/// How the image a [`FunctionPass`] draws stores what it holds.
#[derive(Debug, Clone, Copy)]
pub(super) enum PassStored {
    /// As this, known when compiling.
    Known(Stored),
    /// In this format, in the space the function computes its colours in, known only at runtime
    /// (`CodeEncoding::ColorSpaceAtRuntime`): the function read in that space, so stored as
    /// computed, and its image's `Stored` given at runtime (`HirStoredInSpace`).
    InComputedSpace(Format),
}

impl PassStored {
    pub(super) fn format(&self) -> Format {
        match self {
            PassStored::Known(stored) => stored.format(),
            PassStored::InComputedSpace(format) => *format,
        }
    }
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
        let function = match self.stored {
            PassStored::Known(_) => FunctionShader::of(
                graph,
                self.function,
                self.function_type,
                ImageFilter::default(),
            )?,
            PassStored::InComputedSpace(_) => FunctionShader::in_its_computed_space(
                graph,
                self.function,
                self.function_type,
                ImageFilter::default(),
            )?,
        };
        // Its cost is that of the UiNode whose function it draws, the code it composes from other
        // UiNodes included.
        graph.placing_for(function.returned_by(), |graph| {
            self.add_drawing(graph, &function, entry)
        })
    }

    /// [`Self::add_to`], of `function`, the function wired into it.
    fn add_drawing(
        self,
        graph: &mut IrGraph,
        function: &FunctionShader,
        entry: impl FnOnce(&EntryNames) -> Result<String>,
    ) -> Result<OutputPin<TypedAtConstruction>> {
        let FunctionPass {
            function_type,
            stored,
            image_size,
            vector_fields,
            label,
            ..
        } = self;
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
        let components = {
            let mut split = HirSplitImageSize::new();
            split.size.connect(image_size);
            graph.add_node(split)
        };
        let target = match stored {
            PassStored::Known(stored) => ColorTarget::from(stored),
            PassStored::InComputedSpace(format) => {
                let space = function
                    .read_space()
                    .internal_context("a function stored in its own space is read in none")?;
                let stored = {
                    let mut stored = HirStoredInSpace::new(function_type.encoding, format);
                    stored.space.connect(space.clone())?;
                    graph.add_node(stored)
                };
                ColorTarget::from_pin(function_type.encoding.leaf_type(Form::IMAGE), stored)?
            }
        };
        let color_attachment = {
            let attachment =
                HirInitialColorAttachment::transparent(graph, target.clone(), image_size);
            graph.add_node(attachment)?
        };
        // The pass's pins are named after the fields and bindings as the shader writes them.
        let field = |prelude_name: &str| composed.names().member(UNIFORM_STRUCT, prelude_name);
        let mut pass = HirFullscreenPass::new(
            &composed.wgsl,
            target,
            function.texture_reads(&LeafNames::own(), composed.names())?,
        )?;
        pass.label = Some(label);
        pass.color_attachment.connect(color_attachment);
        pass.input_pin(field(WIDTH_FIELD)?)?
            .connect(components.width)?;
        pass.input_pin(field(HEIGHT_FIELD)?)?
            .connect(components.height)?;
        for (name, pin) in vector_fields {
            (pass.input_pin(field(name)?)?).connect(pin.into_output_pin())?;
        }
        function.plug_bindings(
            &mut pass,
            graph,
            &LeafNames::own(),
            composed.names(),
            composed.names(),
        )?;
        graph.add_node(pass)
    }
}
