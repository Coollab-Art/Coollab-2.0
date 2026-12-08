//! A ValueFunction and every one it calls, composed into the parts of a shader its caller
//! composes: the single values it reads are uniform fields, and the images it reads textures,
//! which the caller declares in its prelude where it binds the rest of its shader's resources
//! (`FunctionLeaf`).

mod placed;
mod sample;
#[cfg(test)]
mod tests;
mod value_read;

use placed::add_placed_function;
pub(crate) use sample::ImageReading;
pub(crate) use sample::reads_images_of;
use sample::{SampledTexels, premultiplied, sample_body_wgsl};
use value_read::{RuntimeSpaces, converted, read_as};
pub(crate) use value_read::{WHITE_AT_ALPHA_ENCODING, encoding_read_as, white_at_alpha_wgsl};

use super::texture_reading::{
    ReadAdapters, SampledRegion, add_texture_reading_part, texture_read_size,
};
use super::{HirConstantSampler, TextureReads, UniformFields, enum_position_pin};
use crate::FRAME_WGSL;
use crate::bakes::add_dilation_expression;
use crate::debug_options::forced_bake_setting;
use crate::encodings::{ProducedEncodings, produced_encoding};
use crate::hir_graph::GraphBuilder;
use crate::ir::{
    HirCapturedFunction, HirConversionFlags, HirMathExpression, HirReadImageSpan, HirRegionCorners,
    HirSplitImageSize, HirValueFunction, IrGraph, IrNode, RowLayout, TextureReadingCode,
    ValueFunctionTable, ValueFunctionType, output_spec,
};
use crate::ir::{HirStored, ValueFunctionInput};
use crate::pin::{
    InputPin, InputPinGroup, OutputPin, OutputPinAddress, PinType, TypedAtConstruction,
};
use crate::shader_interface::INSTRUCTION_COST;
use crate::table::HirPackTable;
use crate::uniform_field::wgsl_type_of;
use crate::wgsl_composer::{
    BindingNames, CodeEnvironment, ComposedShader, PartFunction, WgslComposer, WrittenNames,
};
use crate::worth_baking::{BakeQuestion, baked_read_cost, worth_baking};
use crate::{BakeDecision, BakeLoss, BakeSetting};
use glam::DVec2;
use runtime::NodeId;
use runtime::gpu::texel_conversion::{
    converted_by_flags_wgsl, encoding_conversion_wgsl, value_conversion_wgsl,
};
use runtime::operations::prelude::{DataType, DtyImageSize, DtyNumber, FlagsFiltering, Outside};

use slots::pixels_per_scene_unit;
use slots::{
    AcceptedEncodings, Application, Bounds, CodeEncoding, Dilation, Encoding,
    FOOTPRINT_PLACEHOLDER, GridShape, RadianceToColor, ResolutionSource, SampleType, SlotId,
    SlotType, StorageFormats, StorageRequirement, ValueType,
};
use std::collections::HashMap;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::LazyLock;
use utils::{Error, OptionExt, Result, internal_error, unsupported_error, user_error};

/// The struct of the uniform block a shader [`FunctionShader::compose`] composes reads its single
/// values from.
pub(crate) const UNIFORM_STRUCT: &str = "Inputs";
/// The name of the uniform block's variable.
pub(crate) const UNIFORM_VARIABLE: &str = "inputs";
/// The uniform fields a pass drawing a ValueFunction holds its image's size in, in pixels.
pub(crate) const WIDTH_FIELD: &str = "width_in_pixels";
pub(crate) const HEIGHT_FIELD: &str = "height_in_pixels";
/// The private variable holding the footprint ([`footprint_wgsl`]).
pub(crate) const FOOTPRINT_VARIABLE: &str = "footprint_of_the_entry";

/// The height, in pixels, of the frame a simulation evaluates its functions in, whatever the
/// output's resolution: a particle's footprint is one of its pixels, and a function it reads
/// through the fragment stage is baked at it, so it behaves the same at every resolution.
// TODO(Particles) a setting of the system.
pub(crate) const REFERENCE_FRAME_HEIGHT_IN_PIXELS: u32 = 1024;

/// The footprint a function evaluated in the reference frame starts with
/// ([`REFERENCE_FRAME_HEIGHT_IN_PIXELS`]): one of its pixels, in the scene's units.
pub(crate) fn reference_footprint() -> f64 {
    let reference_frame = DVec2::splat(REFERENCE_FRAME_HEIGHT_IN_PIXELS.into());
    1. / pixels_per_scene_unit(reference_frame)
}

/// The WGSL declaring the footprint: the size, in the scene frame (`slots`'s `frame.rs`), of the
/// area one evaluation stands for, always greater than 0, which any ValueFunction reads through
/// `footprint()`, its widest side - to antialias an edge, pick a level of detail, size a filter -
/// or `footprint_per_axis()`, its extent along each axis. It starts as one pixel of the reference
/// frame ([`REFERENCE_FRAME_HEIGHT_IN_PIXELS`]), which an entry point replaces before it calls a
/// ValueFunction ([`set_footprint_wgsl`]). Beside them `antialiased_step(edge, x)`: `step(edge,
/// x)` softened over one footprint, which drawing a shape calls too. Set by the entry point
/// rather than measured by a derivative, the footprint composes anywhere - in non-uniform control
/// flow, in a compute kernel. See `321-Function Inputs in Particle Kernels.md`.
pub(crate) fn footprint_wgsl() -> &'static str {
    static WGSL: LazyLock<String> = LazyLock::new(|| {
        let pixel = reference_footprint();
        // The floor guards against a degenerate footprint.
        format!(
            "var<private> {FOOTPRINT_VARIABLE}: vec2f = vec2f({pixel:?});\nfn footprint() -> f32 {{ return max({FOOTPRINT_VARIABLE}.x, {FOOTPRINT_VARIABLE}.y); }}\nfn footprint_per_axis() -> vec2f {{ return {FOOTPRINT_VARIABLE}; }}\nfn antialiased_step(edge: f32, x: f32) -> f32 {{ return clamp((x - edge) / max(footprint(), 1e-6) + 0.5, 0.0, 1.0); }}\n"
        )
    });
    &WGSL
}

/// The statement an entry point sets the footprint with, `per_axis` a `vec2f` expression of its
/// extent along each axis, before anything reads it.
pub(crate) fn set_footprint_wgsl(written: &WrittenNames, per_axis: &str) -> Result<String> {
    Ok(format!(
        "{} = {per_axis};",
        written.prelude_item(FOOTPRINT_VARIABLE)?
    ))
}

/// [`set_footprint_wgsl`] in a fragment entry point, `point` the 2D point it evaluates: the
/// pixel's extent, measured by derivatives.
pub(crate) fn fragment_footprint_wgsl(written: &WrittenNames, point: &str) -> Result<String> {
    set_footprint_wgsl(written, &format!("fwidth({point})"))
}

/// What converting a value between encodings, or on a function's wire, calls, which the prelude
/// of a shader composing a [`FunctionShader`] declares beside [`footprint_wgsl`]; compacted away
/// when nothing calls it.
pub(crate) fn conversions_wgsl() -> &'static str {
    static WGSL: LazyLock<String> =
        LazyLock::new(|| encoding_conversion_wgsl().to_owned() + value_conversion_wgsl());
    &WGSL
}

/// How a consumer composing a function filters the images it samples (`sample.rs`)
/// between their texels: by hand by default, measured as fast
/// (`321-Function Inputs in Particle Kernels.md`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ImageFilter {
    /// A hardware sampler: one fetch, but its bilinear fraction is quantized with vendor-specific
    /// precision, so its values differ slightly from one GPU to the next. It filters what it is
    /// given, so it reads the image in premultiplied light, which a conversion pass makes first.
    Hardware,
    /// Four `textureLoad`s mixed in the shader (`runtime::gpu::bilinear_filter`): the same values
    /// on every GPU (`284-Image Inputs and Image Pixels.md`), each texel premultiplied in the
    /// filter.
    ByHand,
}

impl ImageFilter {
    /// What a texture it samples is stored in.
    pub(crate) fn storage_formats(self) -> StorageFormats {
        let filterable = match self {
            ImageFilter::Hardware => true,
            ImageFilter::ByHand => false,
        };
        StorageFormats::Sampled(SampleType::Float { filterable })
    }
}

impl Default for ImageFilter {
    /// By hand: the same values on every GPU, for little cost.
    fn default() -> Self {
        ImageFilter::ByHand
    }
}

/// A ValueFunction wired into a consumer's pin, and every one it calls, resolved in the graph
/// they expanded into. It owns what it read of the graph, so a consumer may compose it in a
/// callee it builds, passing the producers of its leaves as arguments.
#[derive(Clone, Debug)]
pub(crate) struct FunctionShader {
    /// Each one called, after those it calls: once per producer and type it is read as, however
    /// many call it.
    calls: Vec<Called>,
    /// The root's index in `calls`.
    root: usize,
    leaves: Vec<FunctionLeaf>,
    /// How each image it samples is filtered: its consumer's choice.
    filter: ImageFilter,
    /// The UiNode that placed the outermost call whose returned function it composes: what an
    /// IrNode drawing it serves (`IrGraph::placing_for`), the code it composes from other
    /// UiNodes counted there.
    returned_by: Option<NodeId>,
}

/// The code of a [`FunctionShader`] apart from what feeds its leaves - its captures: what crosses a
/// call (`HirCapturedFunction`), read where it lands as the HirNodes it was composed from would be.
#[derive(Clone, Debug)]
pub(crate) struct FunctionCode {
    /// Its root last.
    calls: Vec<Called>,
    /// What each capture is read as, in order.
    capture_kinds: Vec<LeafKind>,
    /// What fed each capture where it was composed, in order.
    capture_types: Vec<PinType>,
    /// Its identity within the session: a hash of the code it composes into and of what it
    /// captures, which two crossings of the same function share.
    key: u64,
}

impl FunctionCode {
    /// What its root computes, as its reader reads it.
    pub(crate) fn read_type(&self) -> &ValueFunctionType {
        #[expect(
            clippy::unwrap_used,
            reason = "`FunctionShader::into_code`, the only constructor, keeps at least its root"
        )]
        self.calls.last().unwrap().read_type()
    }

    pub(crate) fn capture_types(&self) -> &[PinType] {
        &self.capture_types
    }

    /// What each part of the input passing each capture across a call accepts: an image what its
    /// sampling reads, any other as it arrives - a value is converted where it is written into a
    /// uniform field, a Table packed as it is.
    pub(crate) fn capture_accepts(&self) -> Vec<AcceptedEncodings> {
        (self.capture_kinds.iter())
            .map(|kind| match kind {
                LeafKind::Image(accepts) => accepts.clone(),
                LeafKind::Value { .. }
                | LeafKind::Rows { .. }
                | LeafKind::ConversionFlags { .. } => AcceptedEncodings::Any,
            })
            .collect()
    }

    pub(crate) fn key(&self) -> u64 {
        self.key
    }
}

/// What a [`FunctionShader`] reads from its caller's resources, each named apart from the others
/// (`value_<index>`, `image_<index>`): its caller declares it in its prelude, prefixed as
/// [`LeafNames`] says, and connects its producer to the pin binding it.
#[derive(Clone, Debug)]
pub(crate) struct FunctionLeaf {
    pub(crate) name: LeafName,
    pub(crate) producer: OutputPin<TypedAtConstruction>,
    pub(crate) kind: LeafKind,
}

/// The name of a [`FunctionLeaf`], apart from its function's other leaves' (`value_0`,
/// `image_1`).
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(crate) struct LeafName(String);

impl fmt::Display for LeafName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(crate) enum LeafKind {
    /// A single value called as a constant function: a field of the caller's uniform block,
    /// taking a value of `takes`, the ValueType its producer gives, and storing it in `encoding`,
    /// which the compiler converts it into (`UboField::taken_value_type`: an Enum's option as its
    /// number).
    Value {
        takes: ValueType,
        encoding: Encoding,
    },
    /// An image sampled as a function (`Called::Sample`): a `texture_2d<f32>` accepting this, with
    /// how its image spans the frame ([`LeafBindingKind::Image`]).
    Image(AcceptedEncodings),
    /// A Table's rows packed into one buffer of 32-bit words as this lays them out (`HirPackTable`),
    /// read through accessors: a read-only storage `array<u32>`. Its producer is the Table, packed
    /// by the pass binding it, so only a Table ever crosses a call.
    Rows {
        layout: RowLayout,
        /// The leaf holding the `ColorSpace` option its colour members read in a space known
        /// only at runtime are packed in.
        space: Option<usize>,
    },
    /// The flags converting the texels of an image whose encoding is known only at runtime - its
    /// producer - into `to` (`HirConversionFlags`), in the `ColorSpace` option the leaf `space`
    /// holds where `to`'s space is known only at runtime: a field of the caller's uniform block,
    /// a `vec2<i32>` whose bits are the flags.
    ConversionFlags {
        to: CodeEncoding,
        space: Option<usize>,
        filtering: FlagsFiltering,
    },
}

/// One binding a shader composing a [`FunctionShader`] declares for its leaves, under its
/// prelude name ([`LeafNames::binding`]), and connects.
pub(crate) struct LeafBinding<'a> {
    pub(crate) name: String,
    pub(crate) leaf: &'a FunctionLeaf,
    pub(crate) kind: LeafBindingKind<'a>,
}

pub(crate) enum LeafBindingKind<'a> {
    /// A field of the uniform block, taking a value of `takes` and storing it in `encoding`, fed by
    /// the leaf's producer.
    Field {
        takes: ValueType,
        encoding: &'a Encoding,
    },
    /// A `texture_2d<f32>` accepting `accepts`, fed by the leaf's producer, and what the shader
    /// reads of how its image spans the frame, named as `span` says ([`bind_image_span`]).
    Image {
        accepts: &'a AcceptedEncodings,
        span: ImageSpanNames,
    },
    /// A read-only storage `array<u32>` of a Table's rows packed as this lays them out, fed by the
    /// leaf's producer, a Table, packed (`HirPackTable`).
    Rows {
        layout: &'a RowLayout,
        /// What holds the space its colour members are packed in, where known only at runtime.
        space: Option<&'a FunctionLeaf>,
    },
    /// A field of the uniform block holding the flags converting the leaf's producer, an image,
    /// into `to` ([`LeafKind::ConversionFlags`]), computed in `graph` (`HirConversionFlags`).
    ConversionFlags {
        to: &'a CodeEncoding,
        space: Option<&'a FunctionLeaf>,
        filtering: FlagsFiltering,
    },
}

/// The names a shader reading an image as a function gives what it reads of how the image spans
/// the frame (`HirReadImageSpan`): the uniform fields of its region's corners, `vec2f`s, and of
/// what it is outside it, the `i32` position of its [`Outside`] option, and, where the hardware
/// filters it, its sampler, wrapping as that says.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ImageSpanNames {
    pub(crate) region_min: String,
    pub(crate) region_max: String,
    pub(crate) outside: String,
    pub(crate) sampler: Option<String>,
}

impl ImageSpanNames {
    /// As a shader declares them for an image bound as `texture`, filtered as `filter` says.
    pub(crate) fn of(texture: &str, filter: ImageFilter) -> Self {
        Self {
            region_min: format!("{texture}_region_min"),
            region_max: format!("{texture}_region_max"),
            outside: format!("{texture}_outside"),
            sampler: match filter {
                ImageFilter::Hardware => Some(format!("{texture}_sampler")),
                ImageFilter::ByHand => None,
            },
        }
    }

    /// Its uniform fields, each with its WGSL type.
    pub(crate) fn fields(&self) -> [(&str, &str); 3] {
        [
            (&self.region_min, "vec2f"),
            (&self.region_max, "vec2f"),
            (&self.outside, "i32"),
        ]
    }

    /// Each renamed as a composed shader writes it: a field by `field`, the sampler by `binding`.
    pub(crate) fn written(
        &self,
        field: impl Fn(&str) -> Result<String>,
        binding: impl Fn(&str) -> Result<String>,
    ) -> Result<Self> {
        Ok(Self {
            region_min: field(&self.region_min)?,
            region_max: field(&self.region_max)?,
            outside: field(&self.outside)?,
            sampler: self.sampler.as_deref().map(binding).transpose()?,
        })
    }
}

/// Plugs what a shader reads of how `image` spans the frame into `pass`'s pins named as `names`
/// says - each as the shader writes it - read from the image (`HirReadImageSpan`) where the pass
/// binds it, so it never crosses a call: its region's corners, what it is outside it, and a
/// linear sampler wrapping as that says.
pub(crate) fn bind_image_span(
    graph: &mut impl GraphBuilder,
    pass: &mut impl InputPinGroup,
    image: OutputPin<TypedAtConstruction>,
    names: &ImageSpanNames,
) -> Result<()> {
    let span = {
        let mut span = HirReadImageSpan::new();
        span.image.connect(image)?;
        graph.add_node_with_outputs(span)
    };
    let corners = {
        let mut corners = HirRegionCorners::new();
        corners.region.connect(span.region);
        graph.add_node_with_outputs(corners)
    };
    pass.input_pin(&names.region_min)?.connect(corners.min)?;
    pass.input_pin(&names.region_max)?.connect(corners.max)?;
    let outside = enum_position_pin::<Outside>(graph, span.outside)?;
    pass.input_pin(&names.outside)?.connect(outside)?;
    if let Some(sampler) = &names.sampler {
        let linear = graph.add_node(HirConstantSampler::linear(span.address_mode));
        pass.input_pin(sampler)?.connect(linear)?;
    }
    Ok(())
}

/// How the parts of a [`FunctionShader`] read its leaves from its caller's prelude: a value as
/// `<uniform_variable>.<binding>`, an image's texture (and sampler) as `<binding>`
/// ([`Self::binding`]).
pub(crate) struct LeafNames {
    pub(crate) uniform_variable: &'static str,
    pub(crate) prefix: String,
}

impl LeafNames {
    /// How a shader of its own ([`FunctionShader::compose`]) reads its leaves.
    pub(crate) fn own() -> Self {
        Self {
            uniform_variable: UNIFORM_VARIABLE,
            prefix: String::new(),
        }
    }

    /// The name `leaf`'s field or texture is declared under in the caller's prelude.
    pub(crate) fn binding(&self, leaf: &LeafName) -> String {
        format!("{}{leaf}", self.prefix)
    }
}

#[derive(Clone, Debug)]
enum Called {
    Code {
        function: Box<HirValueFunction>,
        /// Each input's id, and the index of what is wired into it in `FunctionShader::calls`.
        bound_functions: Vec<(String, usize)>,
        /// The type its caller reads it as, which differs from what it computes only when a
        /// single value is called as a function, whose arguments it then ignores.
        read: ValueFunctionType,
        /// Each Table it reads, and the leaf of its rows.
        tables: Vec<(ValueFunctionTable, usize)>,
        spaces: SpaceLeaves,
    },
    /// The single value of the leaf at this index, called as a constant function of what its
    /// caller passes.
    Constant {
        leaf: usize,
        read: ValueFunctionType,
        spaces: SpaceLeaves,
    },
    /// The image of the leaf at this index, sampled at the 2D position its caller passes,
    /// filtered as the shader's consumer chooses (`sample.rs`), read as its reader reads it.
    Sample {
        leaf: usize,
        read: ValueFunctionType,
        reading: ImageReading,
        sampled: Sampled,
        spaces: SpaceLeaves,
    },
}

/// What the texels of an image a function samples are in, then converted into what its reader
/// reads.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Sampled {
    /// This encoding, known when compiling: converted by code written for it.
    Known(Encoding),
    /// The image's own, known only at runtime: converted by the flags the leaf at this index
    /// holds ([`LeafKind::ConversionFlags`]), computed then from the image's `Stored`.
    AtRuntime { flags: usize },
}

/// The leaves holding the spaces of the colours a call computes and is read in, where known only
/// at runtime (`CodeEncoding::ColorSpaceAtRuntime`): each the number of a `ColorSpace` Enum's
/// option, a single value wired into the input naming the space.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
struct SpaceLeaves {
    /// What it computes in: a ValueFunction's own, named by one of its inputs.
    computed: Option<usize>,
    /// What its caller reads it in, named by one of the caller's inputs.
    read: Option<usize>,
}

impl Called {
    /// Feeds `hasher` what identifies it: its code, and what it calls and reads, by index.
    fn hash_code(&self, hasher: &mut impl Hasher) -> Result<()> {
        match self {
            Called::Code {
                function,
                bound_functions,
                read,
                tables,
                spaces,
            } => {
                0_u8.hash(hasher);
                function.hash_code(hasher)?;
                (bound_functions, read, spaces).hash(hasher);
                for (table, leaf) in tables {
                    (&table.id, &table.layout, leaf).hash(hasher);
                }
            }
            Called::Constant { leaf, read, spaces } => (1_u8, leaf, read, spaces).hash(hasher),
            Called::Sample {
                leaf,
                read,
                reading,
                sampled,
                spaces,
            } => (2_u8, leaf, read, reading, sampled, spaces).hash(hasher),
        }
        Ok(())
    }

    /// The type its caller reads it as.
    fn read_type(&self) -> &ValueFunctionType {
        match self {
            Called::Code { read, .. }
            | Called::Constant { read, .. }
            | Called::Sample { read, .. } => read,
        }
    }

    fn read_type_mut(&mut self) -> &mut ValueFunctionType {
        match self {
            Called::Code { read, .. }
            | Called::Constant { read, .. }
            | Called::Sample { read, .. } => read,
        }
    }

    fn spaces(&self) -> &SpaceLeaves {
        match self {
            Called::Code { spaces, .. }
            | Called::Constant { spaces, .. }
            | Called::Sample { spaces, .. } => spaces,
        }
    }

    fn spaces_mut(&mut self) -> &mut SpaceLeaves {
        match self {
            Called::Code { spaces, .. }
            | Called::Constant { spaces, .. }
            | Called::Sample { spaces, .. } => spaces,
        }
    }

    /// It in a list of calls where each call of index `index` is at `index + calls_offset`, and
    /// each leaf of index `index` at `new_leaf_indices[index]`.
    fn reindexed(mut self, calls_offset: usize, new_leaf_indices: &[usize]) -> Result<Self> {
        let moved_leaf = |leaf: &mut usize| -> Result<()> {
            *leaf = *new_leaf_indices
                .get(*leaf)
                .with_internal_context(|| format!("no leaf {leaf} to move"))?;
            Ok(())
        };
        match &mut self {
            Called::Code {
                bound_functions,
                tables,
                ..
            } => {
                for (_, index) in bound_functions {
                    *index += calls_offset;
                }
                for (_, leaf) in tables {
                    moved_leaf(leaf)?;
                }
            }
            Called::Constant { leaf, .. }
            | Called::Sample {
                leaf,
                sampled: Sampled::Known(_),
                ..
            } => moved_leaf(leaf)?,
            Called::Sample {
                leaf,
                sampled: Sampled::AtRuntime { flags },
                ..
            } => {
                moved_leaf(leaf)?;
                moved_leaf(flags)?;
            }
        }
        let spaces = self.spaces_mut();
        for leaf in spaces.computed.iter_mut().chain(&mut spaces.read) {
            moved_leaf(leaf)?;
        }
        Ok(self)
    }
}

impl FunctionShader {
    /// Its code, and what feeds each of its leaves, in order: what crosses a call. Identified by
    /// what it composes into, hashed from its parts, never composed.
    pub(crate) fn into_code(self) -> Result<(FunctionCode, Vec<OutputPin<TypedAtConstruction>>)> {
        if self.root + 1 != self.calls.len() {
            return Err(internal_error!(
                "a function's root is call {} of {}, not its last",
                self.root,
                self.calls.len()
            ));
        }
        let key = {
            let mut written = Ok(());
            let key = utils::session_hash_with(|hasher| {
                written = (self.calls.iter()).try_for_each(|called| called.hash_code(hasher));
                for leaf in &self.leaves {
                    (&leaf.kind, leaf.producer.pin_type()).hash(hasher);
                }
            });
            written?;
            key
        };
        let producers = (self.leaves.iter())
            .map(|leaf| leaf.producer.clone())
            .collect();
        let code = FunctionCode {
            capture_types: (self.leaves.iter())
                .map(|leaf| leaf.producer.pin_type())
                .collect(),
            capture_kinds: self.leaves.into_iter().map(|leaf| leaf.kind).collect(),
            calls: self.calls,
            key,
        };
        Ok((code, producers))
    }

    /// What is wired into `pin`, called as `read`: a ValueFunction, converted to its ValueType
    /// and its encoding where it computes others (`encoding_read_as`: a shape drawn), a single
    /// value, called as a constant function of it, or an image, sampled as a function of a 2D
    /// position (`sample.rs`) - filtered as `filter` says, its
    /// consumer's choice. Each Table a ValueFunction reads is a leaf, once per Table and layout,
    /// packed where it is bound ([`LeafKind::Rows`]).
    ///
    /// Each function it reads that `worth_baking` says is worth reading baked - `reader` reading
    /// it - is read through a `HirStored` added to `graph`, which `insert_bakes` bakes.
    pub(crate) fn of(
        graph: &mut IrGraph,
        pin: &InputPin<TypedAtConstruction>,
        read: &ValueFunctionType,
        filter: ImageFilter,
        reader: &BakeReader,
    ) -> Result<Self> {
        Self::read_as(graph, pin, read, filter, ImageReading::OfTheScene, reader)
    }

    /// [`Self::of`], an image wired straight into `pin` read as `reading` says. An image read
    /// through the read functions of code reading it as a texture is read as its convention says
    /// ([`ImageReading::AsATexture`]).
    pub(crate) fn read_as(
        graph: &mut IrGraph,
        pin: &InputPin<TypedAtConstruction>,
        read: &ValueFunctionType,
        filter: ImageFilter,
        reading: ImageReading,
        reader: &BakeReader,
    ) -> Result<Self> {
        let mut calls = Calls {
            graph,
            filter,
            reader,
            appraisals: HashMap::new(),
            calls: Vec::new(),
            resolved: HashMap::new(),
            leaves: Vec::new(),
            returned_by: None,
        };
        let baked_root = calls.baked_root(pin, read)?;
        let pin = baked_root.as_ref().unwrap_or(pin);
        let root = calls.call(pin, read, reading, None, reader.reads)?;
        let Calls {
            calls,
            leaves,
            returned_by,
            ..
        } = calls;
        Ok(Self {
            calls,
            root,
            leaves,
            filter,
            returned_by,
        })
    }

    /// What its root is read in, where it is a colour in a space known only at runtime: the
    /// `ColorSpace` option wired into the input naming it.
    pub(crate) fn read_space(&self) -> Option<&OutputPin<TypedAtConstruction>> {
        let leaf = self.calls.get(self.root)?.spaces().read?;
        self.leaves.get(leaf).map(|leaf| &leaf.producer)
    }

    /// [`Self::returned_by`].
    pub(crate) fn returned_by(&self) -> Option<NodeId> {
        self.returned_by
    }

    pub(crate) fn leaves(&self) -> &[FunctionLeaf] {
        &self.leaves
    }

    /// How it filters the images it samples.
    pub(crate) fn filter(&self) -> ImageFilter {
        self.filter
    }

    /// Its root's function, its parts added to `composer`, whose prelude declares its leaves as
    /// `names` says, [`footprint_wgsl`], [`conversions_wgsl`] and the frame's functions
    /// ([`FRAME_WGSL`]), which an image read calls.
    pub(crate) fn add_to(
        &self,
        composer: &mut WgslComposer,
        names: &LeafNames,
    ) -> Result<PartFunction> {
        // Each one's callees come before it, so their parts are already added.
        let mut parts = Vec::with_capacity(self.calls.len());
        for called in &self.calls {
            parts.push(add_part(composer, called, &parts, self, names)?);
        }
        part_of(&parts, self.root)
    }

    /// Why it needs the fragment stage - a derivative, a sample choosing its own level - in the
    /// code of a ValueFunction it calls; empty when it runs in any stage. What it generates
    /// around them, its constants and its image reads (`textureSampleLevel`), never does. A
    /// compute consumer bakes a function needing it, which it can never compose.
    pub(crate) fn fragment_stage_uses(&self) -> Result<Vec<FunctionFragmentStageUse>> {
        let mut uses = Vec::new();
        for called in &self.calls {
            let Called::Code { function, .. } = called else {
                continue;
            };
            uses.extend((function.fragment_stage_uses()?.into_iter()).map(|found| {
                FunctionFragmentStageUse {
                    what: found.what,
                    function: found.function,
                    of: function.label.clone(),
                }
            }));
        }
        Ok(uses)
    }

    /// The texture of the image it is, when it is one sampled ([`sampled_image_wired_into`]), as
    /// `names` names it.
    pub(crate) fn sampled_image_binding(&self, names: &LeafNames) -> Option<String> {
        self.sampled_binding_of(self.root, names)
    }

    /// The texture of the image the call `index` samples, if it samples one, as `names` names it.
    fn sampled_binding_of(&self, index: usize, names: &LeafNames) -> Option<String> {
        let Some(Called::Sample { leaf, .. }) = self.calls.get(index) else {
            return None;
        };
        Some(names.binding(&self.leaves.get(*leaf)?.name))
    }

    /// What a shader composing it declares for its leaves, named as `names` says: a field for a
    /// value, a texture for an image, with how it spans the frame.
    pub(crate) fn bindings(&self, names: &LeafNames) -> Vec<LeafBinding<'_>> {
        let mut bindings = Vec::new();
        for leaf in &self.leaves {
            let name = names.binding(&leaf.name);
            match &leaf.kind {
                LeafKind::Value { takes, encoding } => bindings.push(LeafBinding {
                    name,
                    leaf,
                    kind: LeafBindingKind::Field {
                        takes: *takes,
                        encoding,
                    },
                }),
                LeafKind::Rows { layout, space } => bindings.push(LeafBinding {
                    name,
                    leaf,
                    kind: LeafBindingKind::Rows {
                        layout,
                        space: space.and_then(|space| self.leaves.get(space)),
                    },
                }),
                LeafKind::ConversionFlags {
                    to,
                    space,
                    filtering,
                } => bindings.push(LeafBinding {
                    name,
                    leaf,
                    kind: LeafBindingKind::ConversionFlags {
                        to,
                        space: space.and_then(|space| self.leaves.get(space)),
                        filtering: *filtering,
                    },
                }),
                LeafKind::Image(accepts) => bindings.push(LeafBinding {
                    kind: LeafBindingKind::Image {
                        accepts,
                        span: ImageSpanNames::of(&name, self.filter),
                    },
                    name,
                    leaf,
                }),
            }
        }
        bindings
    }

    /// The textures among its bindings, named as `leaf_names` says, as `shader` names them, and
    /// what each accepts: what the pass running `shader` samples.
    pub(crate) fn texture_reads(
        &self,
        leaf_names: &LeafNames,
        shader: &BindingNames,
    ) -> Result<TextureReads> {
        let mut reads = Vec::new();
        for LeafBinding { name, kind, .. } in self.bindings(leaf_names) {
            match kind {
                LeafBindingKind::Image { accepts, .. } => {
                    // Compacted away where no read of it is called.
                    if let Some(texture) = shader.binding_if_kept(&name) {
                        reads.push((texture.to_owned(), accepts.clone()));
                    }
                }
                LeafBindingKind::Field { .. }
                | LeafBindingKind::Rows { .. }
                | LeafBindingKind::ConversionFlags { .. } => {}
            }
        }
        Ok(TextureReads::ByName(reads))
    }

    /// Plugs `pass`'s pins of its bindings, named as `leaf_names` says, each named after the
    /// field or binding as the shaders write it: a field as `field_names` names it in the uniform
    /// block, declared and fed by its leaf; a texture as `binding_names` names it, fed by its
    /// leaf, with how its image spans the frame read in `graph` ([`bind_image_span`]); rows too,
    /// fed by its Table packed in `graph`.
    pub(crate) fn plug_bindings(
        &self,
        pass: &mut (impl UniformFields + InputPinGroup),
        graph: &mut IrGraph,
        leaf_names: &LeafNames,
        field_names: &BindingNames,
        binding_names: &BindingNames,
    ) -> Result<()> {
        for LeafBinding { name, leaf, kind } in self.bindings(leaf_names) {
            match kind {
                LeafBindingKind::Field { takes, encoding } => {
                    let field = field_names.member(UNIFORM_STRUCT, &name)?;
                    pass.declare_uniform_field_taking(field, takes, *encoding, None)?;
                    pass.input_pin(field)?.connect(leaf.producer.clone())?;
                }
                LeafBindingKind::Image { span, .. } => {
                    // Compacted away, its sampler too, where no read of it is called: what
                    // spans the frame stays a field of the uniform block.
                    let mut span = span.clone();
                    match binding_names.binding_if_kept(&name) {
                        Some(texture) => {
                            pass.input_pin(texture)?.connect(leaf.producer.clone())?;
                        }
                        None => span.sampler = None,
                    }
                    let span = span.written(
                        |field| Ok(field_names.member(UNIFORM_STRUCT, field)?.to_owned()),
                        |binding| Ok(binding_names.binding(binding)?.to_owned()),
                    )?;
                    bind_image_span(graph, pass, leaf.producer.clone(), &span)?;
                }
                LeafBindingKind::Rows { layout, space } => {
                    // Compacted away where no accessor of it is called.
                    let Some(binding) = binding_names.binding_if_kept(&name) else {
                        continue;
                    };
                    pass.declare_packed_rows(binding)?;
                    let packed = {
                        let mut rows = HirPackTable::new(layout.clone());
                        rows.table.connect(leaf.producer.clone())?;
                        if let Some(space) = space {
                            rows.pack_in_space_of(space.producer.clone())?;
                        }
                        graph.add_node(rows)?
                    };
                    pass.input_pin(binding)?.connect(packed)?;
                }
                LeafBindingKind::ConversionFlags {
                    to,
                    space,
                    filtering,
                } => {
                    let field = field_names.member(UNIFORM_STRUCT, &name)?;
                    pass.declare_uniform_field_taking(
                        field,
                        ValueType::IntVector2,
                        Encoding::IntVector2,
                        None,
                    )?;
                    let flags = {
                        let mut flags =
                            HirConversionFlags::new(*to, filtering, RadianceToColor::default());
                        flags.image.connect(leaf.producer.clone())?;
                        if let Some(space) = space {
                            flags.set_space(space.producer.clone())?;
                        }
                        graph.add_node(flags)
                    };
                    pass.input_pin(field)?.connect(flags)?;
                }
            }
        }
        Ok(())
    }

    /// The shader of its own: each function a part of it, the uniform block holding
    /// `consumer_fields` (each a name and a WGSL type) and the single values, its images bound
    /// after it, and the entry point `entry` writes, given the written name of the root
    /// function - which sets the footprint ([`FOOTPRINT_VARIABLE`]). Its leaves are bound as
    /// [`Self::bindings`] says of [`LeafNames::own`].
    pub(crate) fn compose(
        &self,
        consumer_fields: &[(&str, &str)],
        entry: impl FnOnce(&WrittenNames, &str) -> Result<String>,
    ) -> Result<ComposedShader> {
        self.compose_from(&self.prelude_wgsl(consumer_fields, &[])?, entry)
    }

    /// [`Self::compose`] for a mesh pass: its fragment stage, `fragment` writing its entry point,
    /// and a vertex stage written by `vertex`, which cannot call the composed function. Both
    /// declare one prelude - the uniform block, the leaves' bindings, then `consumer_bindings`,
    /// each a declaration with no attribute (`var<storage, read> sizes: array<vec2f>;`) - so a
    /// binding both stages read agrees in each.
    pub(crate) fn compose_with_vertex(
        &self,
        consumer_fields: &[(&str, &str)],
        consumer_bindings: &[String],
        vertex: impl FnOnce(&WrittenNames) -> Result<String>,
        fragment: impl FnOnce(&WrittenNames, &str) -> Result<String>,
    ) -> Result<(ComposedShader, ComposedShader)> {
        let prelude = self.prelude_wgsl(consumer_fields, consumer_bindings)?;
        let vertex = WgslComposer::new(&prelude)?.finish(vertex)?;
        Ok((vertex, self.compose_from(&prelude, fragment)?))
    }

    fn compose_from(
        &self,
        prelude: &str,
        entry: impl FnOnce(&WrittenNames, &str) -> Result<String>,
    ) -> Result<ComposedShader> {
        let mut composer = WgslComposer::new(prelude)?;
        let root = self.add_to(&mut composer, &LeafNames::own())?;
        composer.finish(|written| entry(written, written.function(root)?))
    }

    /// The prelude of a shader of its own ([`prelude_wgsl_of`]).
    fn prelude_wgsl(
        &self,
        consumer_fields: &[(&str, &str)],
        consumer_bindings: &[String],
    ) -> Result<String> {
        prelude_wgsl_of(
            &[(self, &LeafNames::own())],
            consumer_fields,
            consumer_bindings,
            0,
        )
    }
}

/// The prelude of a shader composing each of `shaders`, its leaves named as its [`LeafNames`] say,
/// each reading [`UNIFORM_VARIABLE`]: one uniform block holding `consumer_fields` (each a name
/// and a WGSL type) then their single values, then their textures, samplers and rows, then
/// `consumer_bindings`, all in the bind group `group`; then the footprint, the conversions and
/// the frame's functions.
pub(crate) fn prelude_wgsl_of(
    shaders: &[(&FunctionShader, &LeafNames)],
    consumer_fields: &[(&str, &str)],
    consumer_bindings: &[String],
    group: u32,
) -> Result<String> {
    let mut members = (consumer_fields.iter())
        .map(|(name, ty)| format!("{name}: {ty}"))
        .collect::<Vec<_>>();
    let mut bindings = Vec::new();
    for (shader, names) in shaders {
        for LeafBinding { name, kind, .. } in shader.bindings(names) {
            match kind {
                LeafBindingKind::Field { encoding, .. } => {
                    members.push(format!("{name}: {}", wgsl_type_of(encoding)?));
                }
                LeafBindingKind::Image { span, .. } => {
                    bindings.push(format!("var {name}: texture_2d<f32>;"));
                    if let Some(sampler) = &span.sampler {
                        bindings.push(format!("var {sampler}: sampler;"));
                    }
                    members
                        .extend((span.fields().iter()).map(|(field, ty)| format!("{field}: {ty}")));
                }
                LeafBindingKind::Rows { .. } => {
                    bindings.push(format!("var<storage, read> {name}: array<u32>;"));
                }
                LeafBindingKind::ConversionFlags { .. } => {
                    members.push(format!("{name}: {}", wgsl_type_of(&Encoding::IntVector2)?));
                }
            }
        }
    }
    let mut prelude = String::new();
    let mut binding = 0;
    if !members.is_empty() {
        prelude += &format!(
            "struct {UNIFORM_STRUCT} {{ {} }}\n@group({group}) @binding(0) var<uniform> {UNIFORM_VARIABLE}: {UNIFORM_STRUCT};\n",
            members.join(", ")
        );
        binding += 1;
    }
    for declaration in bindings.iter().chain(consumer_bindings) {
        prelude += &format!("@group({group}) @binding({binding}) {declaration}\n");
        binding += 1;
    }
    Ok(prelude + footprint_wgsl() + conversions_wgsl() + FRAME_WGSL)
}

/// Why a [`FunctionShader`] needs the fragment stage: one use, located by the function it is
/// written in.
#[derive(Clone, Debug)]
pub(crate) struct FunctionFragmentStageUse {
    /// What the code wrote, as WGSL spells it: `dpdx`, `textureSample`...
    pub(crate) what: &'static str,
    /// The function it is written in, by the name its author gave it.
    pub(crate) function: String,
    /// The label of the ValueFunction whose code it is, when it has one.
    pub(crate) of: Option<String>,
}

/// The error a consumer that cannot bake a function gives for `uses`, why it needs the fragment
/// stage, each located.
pub(crate) fn needs_the_fragment_stage_error(
    uses: &[FunctionFragmentStageUse],
    consumer: &str,
) -> Error {
    let reasons = (uses.iter())
        .map(|found| match &found.of {
            Some(label) => format!("`{}` in `{}` of {label}", found.what, found.function),
            None => format!("`{}` in `{}`", found.what, found.function),
        })
        .collect::<Vec<_>>()
        .join(", ");
    user_error!("{consumer} reads a function needing the fragment stage, through {reasons}").fix(
        "compute it without derivatives or `textureSample` (`textureSampleLevel` runs anywhere), or read it as a function of a 2D position, which is baked",
    )
}

/// What a pin is wired to, as a ValueFunction calls it.
enum Wired {
    Code(Box<HirValueFunction>),
    /// Code that crossed a call, its captures read from its pins.
    Captured(Box<HirCapturedFunction>),
    /// A single value, typed as it produces, not as the pin reads it.
    Value(OutputPin<TypedAtConstruction>),
    /// Stored data - an image, a row of texels - sampled as a function of its grid.
    Sample(OutputPin<TypedAtConstruction>),
}

/// The switch of the code wired into `pin` - a ValueFunction's, or that of the UiNode a function
/// crossing a call comes from - saying whether a composition reads it baked; `None` for anything
/// but code. `bakes.force` overrides it.
pub(crate) fn bake_setting_wired_into(
    graph: &IrGraph,
    pin: &InputPin<TypedAtConstruction>,
) -> Result<Option<BakeSetting>> {
    let address = pin.require_producer()?.address;
    let own = match graph.nodes.get(address.node.0) {
        Some(IrNode::ValueFunction(function)) => function.bake,
        Some(IrNode::CapturedFunction(captured)) => captured.bake,
        _ => return Ok(None),
    };
    Ok(Some(forced_bake_setting().unwrap_or(own)))
}

fn wired_into(graph: &IrGraph, pin: &InputPin<TypedAtConstruction>) -> Result<Wired> {
    let address = pin.require_producer()?.address;
    let node = (graph.nodes.get(address.node.0))
        .with_internal_context(|| format!("the pin `{}` reads no IrNode", pin.name))?;
    match node {
        IrNode::ValueFunction(function) => return Ok(Wired::Code(function.clone())),
        IrNode::CapturedFunction(captured) => return Ok(Wired::Captured(captured.clone())),
        _ => {}
    }
    let pin_type = output_spec(&graph.nodes, address)?.pin_type;
    let is_texture = pin_type.as_data().is_some_and(DataType::is_texture);
    match pin_type {
        PinType::ValueFunction(_) => Err(unsupported_error!(
            "calling the {pin_type} wired into `{}`, which no ValueFunction computes",
            pin.name
        )),
        PinType::Data(_) if is_texture => {
            Ok(Wired::Sample(OutputPin::new_typed(address, pin_type)))
        }
        PinType::Data(_) => Ok(Wired::Value(OutputPin::new_typed(address, pin_type))),
    }
}

/// The image wired into `pin`, when what is wired is one sampled - an image, or a function that
/// crossed a call being one - rather than code: what gives a reading of it its resolution. Asks
/// the root only, never resolving the code.
pub(crate) fn sampled_image_wired_into(
    graph: &IrGraph,
    pin: &InputPin<TypedAtConstruction>,
) -> Result<Option<OutputPin<TypedAtConstruction>>> {
    match wired_into(graph, pin)? {
        Wired::Sample(image) => Ok(Some(image)),
        Wired::Captured(captured) => match captured.code().calls.last() {
            Some(Called::Sample { leaf, .. }) => {
                let capture = (captured.captures.get(*leaf))
                    .with_internal_context(|| format!("no capture {leaf} of a captured image"))?;
                Ok(Some(capture.require_producer()?))
            }
            Some(Called::Code { .. } | Called::Constant { .. }) | None => Ok(None),
        },
        Wired::Code(_) | Wired::Value(_) => Ok(None),
    }
}

/// The ValueFunctions, single values and images called, resolved as the wiring is walked.
struct Calls<'a> {
    /// Where a function read baked gets its `HirStored`.
    graph: &'a mut IrGraph,
    /// How each image sampled is filtered.
    filter: ImageFilter,
    reader: &'a BakeReader,
    /// What each producer of code costs, what it reads decided first, and how it reads each of
    /// its inputs ([`Self::appraise`]).
    appraisals: HashMap<OutputPinAddress, Appraisal>,
    calls: Vec<Called>,
    /// The index in `calls` of each call: a ValueFunction read along several paths (a diamond) is
    /// resolved once.
    resolved: HashMap<CallKey, usize>,
    leaves: Vec<FunctionLeaf>,
    /// [`FunctionShader::returned_by`].
    returned_by: Option<NodeId>,
}

/// What reads a [`FunctionShader`], as [`worth_baking`] weighs it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BakeReader {
    /// The grid the points it evaluates the function at are, its footprint one of its pixels: the
    /// size a bake it reads is taken at, as many texels as it has points. `None` where its points
    /// are no grid it knows - a particle, a sprite's pixel -: nothing is baked for cost, since a
    /// bake could be read finer than its texels.
    pub(crate) resolution: Option<OutputPin<DtyImageSize>>,
    /// How many times it evaluates the function per point.
    pub(crate) reads: f64,
}

impl BakeReader {
    /// A reader of the function once per pixel of an image of `resolution`.
    pub(crate) fn pixels_of(resolution: OutputPin<DtyImageSize>) -> Self {
        Self {
            resolution: Some(resolution),
            reads: 1.,
        }
    }

    /// A reader of the function once per point of no grid it knows.
    pub(crate) fn without_grid() -> Self {
        Self {
            resolution: None,
            reads: 1.,
        }
    }
}

/// What one evaluation of a producer costs, what it reads decided first ([`Calls::appraise`]).
struct Appraisal {
    cost: f64,
    /// How code reads each of its inputs that may be read baked.
    inputs: Vec<InputDecision>,
}

/// Whether code reads what is wired into one of its inputs through a bake.
#[derive(Clone, Debug)]
struct InputDecision {
    input: SlotId,
    /// How many times one evaluation of the code calls it.
    reads: f64,
    decision: BakeDecision,
    /// The size its bake takes, where it loses no detail.
    resolution: Option<OutputPin<DtyImageSize>>,
    reach: BakeReach,
}

/// Where an input may be read baked, as [`Calls::bake_candidate`] finds it.
struct BakeCandidate {
    /// The size its bake would take, where it loses no detail.
    resolution: Option<OutputPin<DtyImageSize>>,
    /// How its bake would change the image beyond its resolution, where it would.
    loss: Option<BakeLoss>,
    setting: BakeSetting,
    reach: BakeReach,
}

/// How a bake of a function read as `read`, at `resolution` - `None` where none loses no detail -
/// would change the image beyond its resolution: a row covers the arguments from 0 to 1, and
/// nothing yet says the arguments a function of a number is read at lie there.
fn bake_loss(
    read: &ValueFunctionType,
    resolution: Option<&OutputPin<DtyImageSize>>,
) -> Result<Option<BakeLoss>> {
    Ok(
        if GridShape::of_function(&read.form)? == GridShape::Texture1D {
            Some(BakeLoss::Range)
        } else if resolution.is_none() {
            Some(BakeLoss::Detail)
        } else {
            None
        },
    )
}

/// How far from its reader's points code reads an input: what its bake covers.
#[derive(Clone, Debug)]
enum BakeReach {
    AtItsPoints,
    /// As far as the expression of its `bounds` gives (`Bounds::Dilate`), of the single values
    /// wired into the inputs it names, each given with its name.
    By {
        expression: String,
        values: Vec<(String, OutputPin<TypedAtConstruction>)>,
    },
    /// Anywhere: `Bounds::Unbounded`, or bounds naming an input a function is wired into.
    Anywhere,
}

impl BakeReach {
    /// How far from its point the code of `function`, in `graph`, reads `input`, as its `bounds`
    /// say.
    fn of_bounds(
        graph: &IrGraph,
        function: &HirValueFunction,
        input: &ValueFunctionInput,
    ) -> Result<Self> {
        let expression = match &input.bounds {
            None | Some(Bounds::AtThePoint) => return Ok(Self::AtItsPoints),
            Some(Bounds::Unbounded) => return Ok(Self::Anywhere),
            Some(Bounds::Dilate(expression)) => expression,
        };
        let mut values = Vec::new();
        for pin in HirMathExpression::new(expression.as_str()).input_pins() {
            let name = pin.name();
            if name == FOOTPRINT_PLACEHOLDER {
                continue;
            }
            let named = (function
                .inputs
                .iter()
                .find(|named| named.id.as_str() == name))
            .with_internal_context(|| {
                format!("the bounds of `{}` read `{name}`, no input", input.id)
            })?;
            match wired_into(graph, &named.pin)? {
                Wired::Value(value) => values.push((name.to_owned(), value)),
                // Computed by code: how far it reaches is unknown before it runs.
                Wired::Sample(_) | Wired::Captured(_) | Wired::Code(_) => {
                    return Ok(Self::Anywhere);
                }
            }
        }
        Ok(Self::By {
            expression: expression.clone(),
            values,
        })
    }
}

/// What one evaluation of the call `index` of `calls` costs, each composed as it was where its
/// code was resolved, `costs` the cost of each call found so far.
fn code_cost(
    calls: &[Called],
    index: usize,
    filter: ImageFilter,
    costs: &mut Vec<Option<f64>>,
) -> Result<f64> {
    if let Some(Some(cost)) = costs.get(index) {
        return Ok(*cost);
    }
    let cost = match calls
        .get(index)
        .with_internal_context(|| format!("no call {index}"))?
    {
        Called::Code {
            function,
            bound_functions,
            ..
        } => {
            let profile = function.cost_profile()?;
            let mut cost = profile.own_cost;
            for (id, bound) in bound_functions {
                let reads = profile.reads_of(&SlotId::new(id)?);
                cost += reads * code_cost(calls, *bound, filter, costs)?;
            }
            cost
        }
        Called::Constant { .. } => INSTRUCTION_COST,
        Called::Sample { .. } => baked_read_cost(filter),
    };
    if let Some(slot) = costs.get_mut(index) {
        *slot = Some(cost);
    }
    Ok(cost)
}

/// What a call is resolved once for ([`Calls::resolved`]).
#[derive(PartialEq, Eq, Hash)]
struct CallKey {
    producer: OutputPinAddress,
    read: ValueFunctionType,
    /// How an image it is or returns is read; `None` for code and a value, one call however their
    /// reader reads images.
    image_reading: Option<ImageReading>,
    /// The leaf holding the space a colour read in a space known only at runtime is read in.
    read_space: Option<usize>,
}

/// The leaf holding each input of a ValueFunction naming the space a colour of it is in, known
/// only at runtime ([`Calls::named_spaces`]).
struct NamedSpaces(Vec<(SlotId, usize)>);

impl NamedSpaces {
    /// The leaf holding the space `space` names, for a slot naming one.
    fn leaf_of(&self, space: Option<&SlotId>) -> Result<Option<usize>> {
        let Some(space) = space else {
            return Ok(None);
        };
        (self.0.iter())
            .find_map(|(named, leaf)| (named == space).then_some(*leaf))
            .with_internal_context(|| format!("no leaf holds the space `{space}`"))
            .map(Some)
    }
}

impl Calls<'_> {
    /// What is wired into `pin`, read as `read`, an image it is or returns read as `reading`
    /// says, a colour read in a space known only at runtime in the one the leaf `read_space`
    /// holds - else in the one it is computed in: its index in `calls`, those it calls before it.
    /// It is evaluated `evaluations` times per point of the reader.
    fn call(
        &mut self,
        pin: &InputPin<TypedAtConstruction>,
        read: &ValueFunctionType,
        reading: ImageReading,
        read_space: Option<usize>,
        evaluations: f64,
    ) -> Result<usize> {
        let wired = wired_into(self.graph, pin)?;
        // Code and a value are one call however their reader reads images: each image the code
        // reads is read as its own input says.
        let image_reading = match wired {
            Wired::Captured(_) | Wired::Sample(_) => Some(reading),
            Wired::Code(_) | Wired::Value(_) => None,
        };
        let key = CallKey {
            producer: pin.require_producer()?.address,
            read: read.clone(),
            image_reading,
            read_space,
        };
        if let Some(&index) = self.resolved.get(&key) {
            return Ok(index);
        }
        let mut called = match wired {
            Wired::Captured(captured) => {
                // Walked from the root down: the first is the outermost.
                self.returned_by = self.returned_by.or(captured.returned_by);
                self.splice(&captured, read, reading, read_space)?
            }
            Wired::Code(function) => {
                self.appraise(pin, evaluations)?;
                let decisions = (self.appraisals.get(&key.producer))
                    .map(|appraisal| appraisal.inputs.clone())
                    .unwrap_or_default();
                let spaces = self.named_spaces(&function)?;
                let bound_functions =
                    self.call_inputs(&function, &spaces, &decisions, evaluations)?;
                let tables = (function.tables.iter())
                    .map(|table| {
                        let producer = table.pin.require_producer()?;
                        let rows = LeafKind::Rows {
                            layout: table.layout.clone(),
                            space: spaces.leaf_of(table.space.as_ref())?,
                        };
                        Ok((table.clone(), self.leaf(producer, rows, "rows")))
                    })
                    .collect::<Result<_>>()?;
                let computed = self.computed_space_leaf(&function, &spaces, &bound_functions)?;
                Called::Code {
                    function,
                    bound_functions,
                    read: read.clone(),
                    tables,
                    spaces: SpaceLeaves {
                        computed,
                        read: read_space,
                    },
                }
            }
            Wired::Value(producer) => {
                let takes = (producer.pin_type().slot_type())
                    .and_then(|slot_type| slot_type.as_leaf().map(|leaf| *leaf.value_type()))
                    .with_internal_context(|| {
                        format!("the value wired into `{}` is of no ValueType", pin.name)
                    })?;
                // A colour read in a space known only at runtime is written as a CPU value holds
                // it, then converted into that space.
                let encoding = match read.encoding {
                    CodeEncoding::Fixed(encoding) => encoding,
                    CodeEncoding::ColorSpaceAtRuntime { .. } => Encoding::of_cpu_value(
                        read.encoding.value_type(),
                    )
                    .with_internal_context(|| {
                        format!(
                            "a {} has no CPU encoding",
                            read.encoding.value_type().label()
                        )
                    })?,
                };
                Called::Constant {
                    leaf: self.leaf(producer, LeafKind::Value { takes, encoding }, "value"),
                    read: read.clone(),
                    spaces: SpaceLeaves {
                        computed: None,
                        read: read_space,
                    },
                }
            }
            Wired::Sample(image) => {
                let stored = image.pin_type().data()?.texture_grid();
                if stored != Some(GridShape::of_function(&read.form)?) {
                    return Err(unsupported_error!(
                        "reading the {} wired into `{}` as a {}, a function of another grid",
                        image.pin_type(),
                        pin.name,
                        PinType::ValueFunction(read.clone())
                    ));
                }
                let known = match read.encoding {
                    CodeEncoding::Fixed(encoding) => Some(encoding),
                    CodeEncoding::ColorSpaceAtRuntime { .. } => {
                        self.arriving_color_encoding(&image)?
                    }
                };
                let (leaf, sampled) = match known {
                    Some(encoding) => {
                        let accepts = sampled_accepts(self.filter, encoding, reading);
                        let leaf = self.leaf(image, LeafKind::Image(accepts), "image");
                        (leaf, Sampled::Known(encoding))
                    }
                    None => {
                        let flags = self.conversion_flags_leaf(
                            image.clone(),
                            read.encoding,
                            read_space,
                            reading,
                        );
                        let leaf =
                            self.leaf(image, LeafKind::Image(AcceptedEncodings::Any), "image");
                        (leaf, Sampled::AtRuntime { flags })
                    }
                };
                Called::Sample {
                    leaf,
                    read: read.clone(),
                    reading,
                    sampled,
                    spaces: SpaceLeaves {
                        computed: None,
                        read: read_space,
                    },
                }
            }
        };
        // A colour read in a space known only at runtime that its reader names none of - a
        // function called by the domain rule, a bake - is read in the space it is computed in,
        // so converted by nothing.
        if read.encoding.fixed().is_none() {
            let spaces = called.spaces_mut();
            spaces.read = spaces.read.or(spaces.computed);
        }
        self.calls.push(called);
        let index = self.calls.len() - 1;
        self.resolved.insert(key, index);
        Ok(index)
    }

    /// The encoding the colours of `image`, read in a space known only at runtime, are sampled in
    /// when known when compiling: its producer's, as it is, then converted by the flags of each
    /// space it may be read in. `None` for an image whose encoding only its data knows (a file
    /// loaded), or of another ValueType (a radiance, tonemapped on the way): sampled as it
    /// arrives, then converted by flags computed at runtime from its `Stored`.
    fn arriving_color_encoding(
        &self,
        image: &OutputPin<TypedAtConstruction>,
    ) -> Result<Option<Encoding>> {
        let produced =
            produced_encoding(self.graph, &mut ProducedEncodings::default(), image.address)?;
        Ok(produced
            .map(|held| held.encoding())
            .filter(|encoding| encoding.value_type() == ValueType::Color))
    }

    /// The leaf of the flags converting the texels of `image`, sampled as it arrives and read as
    /// `reading` says by this shader's filter, into `to`, in the space the leaf `space` holds
    /// where `to`'s is known only at runtime ([`LeafKind::ConversionFlags`]).
    fn conversion_flags_leaf(
        &mut self,
        image: OutputPin<TypedAtConstruction>,
        to: CodeEncoding,
        space: Option<usize>,
        reading: ImageReading,
    ) -> usize {
        let filtering = flags_filtering(self.filter, reading);
        let kind = LeafKind::ConversionFlags {
            to,
            space,
            filtering,
        };
        self.leaf(image, kind, "flags")
    }

    /// What is wired into each input of `function`, called as its code reads it, the colours of
    /// one naming a space known only at runtime read in the one `spaces` holds - read through a
    /// bake where `decisions` say so, `function` evaluated `evaluations` times per point of the
    /// reader: each input's id, and its index in `calls`.
    fn call_inputs(
        &mut self,
        function: &HirValueFunction,
        spaces: &NamedSpaces,
        decisions: &[InputDecision],
        evaluations: f64,
    ) -> Result<Vec<(String, usize)>> {
        let texture_reading =
            (function.texture_reading_code()).map_or(&[][..], TextureReadingCode::reads);
        (function.inputs.iter())
            .map(|input| {
                // A function lifted or called by the domain rule is called as it computes.
                let read = match input.application {
                    Application::Direct => input.reads.clone(),
                    Application::Lifted | Application::ByDomainRule => input.wired_type()?,
                };
                let input_reading =
                    if (texture_reading.iter()).any(|inputs| inputs.function_input == input.id) {
                        ImageReading::AsATexture
                    } else {
                        ImageReading::OfTheScene
                    };
                let read_space = spaces.leaf_of(input.space.as_ref())?;
                let decided = decisions.iter().find(|decided| decided.input == input.id);
                let baked = match decided {
                    Some(decided) if decided.decision.baked => Some(self.read_baked(
                        input.pin.require_producer()?,
                        &read,
                        decided.resolution,
                        &decided.reach,
                        format!("the input `{}` read baked", input.id),
                    )?),
                    Some(_) | None => None,
                };
                let reads = decided.map_or(1., |decided| decided.reads);
                Ok((
                    input.id.to_string(),
                    self.call(
                        baked.as_ref().unwrap_or(&input.pin),
                        &read,
                        input_reading,
                        read_space,
                        evaluations * reads,
                    )?,
                ))
            })
            .collect()
    }

    /// What is wired into `pin` read through a bake when its reader reads it more than once per
    /// point and `worth_baking` says so: the pin reading the bake.
    fn baked_root(
        &mut self,
        pin: &InputPin<TypedAtConstruction>,
        read: &ValueFunctionType,
    ) -> Result<Option<InputPin<TypedAtConstruction>>> {
        let reads = self.reader.reads;
        if reads <= 1. {
            return Ok(None);
        }
        let Some(setting) = self.bake_setting_of(pin, read)? else {
            return Ok(None);
        };
        let cost = self.appraise(pin, reads)?;
        let resolution = self.reader.resolution;
        let decision = worth_baking(&BakeQuestion {
            reads,
            cost,
            baked_read_cost: baked_read_cost(self.filter),
            loss: bake_loss(read, resolution.as_ref())?,
            needs_fragment_stage: false,
            setting,
        });
        self.record(pin, reads, cost, decision)?;
        if !decision.baked {
            return Ok(None);
        }
        let label = "a function read baked".to_owned();
        Ok(Some(self.read_baked(
            pin.require_producer()?,
            read,
            resolution,
            &BakeReach::AtItsPoints,
            label,
        )?))
    }

    /// What one evaluation of what is wired into `pin` costs, evaluated `evaluations` times per
    /// point of the reader, each function it reads decided first - from the inside out: a call
    /// read baked costs reading its bake. Each of code's inputs decided ([`Appraisal`]).
    fn appraise(&mut self, pin: &InputPin<TypedAtConstruction>, evaluations: f64) -> Result<f64> {
        let producer = pin.require_producer()?.address;
        if let Some(appraisal) = self.appraisals.get(&producer) {
            return Ok(appraisal.cost);
        }
        let (cost, inputs) = match wired_into(self.graph, pin)? {
            Wired::Value(_) => (INSTRUCTION_COST, Vec::new()),
            Wired::Sample(_) => (baked_read_cost(self.filter), Vec::new()),
            Wired::Captured(captured) => {
                let calls = &captured.code().calls;
                let root = calls.len().checked_sub(1);
                let root =
                    root.with_internal_context(|| "a captured function of no code".to_owned())?;
                let cost = code_cost(calls, root, self.filter, &mut vec![None; calls.len()])?;
                (cost, Vec::new())
            }
            Wired::Code(function) => self.appraise_code(&function, evaluations)?,
        };
        self.appraisals.insert(producer, Appraisal { cost, inputs });
        Ok(cost)
    }

    /// [`Self::appraise`] of `function`.
    fn appraise_code(
        &mut self,
        function: &HirValueFunction,
        evaluations: f64,
    ) -> Result<(f64, Vec<InputDecision>)> {
        let profile = function.cost_profile()?;
        let mut cost = profile.own_cost;
        let mut decisions = Vec::new();
        for input in &function.inputs {
            let reads = profile.reads_of(&input.id);
            if reads == 0. {
                continue;
            }
            let input_cost = self.appraise(&input.pin, evaluations * reads)?;
            let Some(BakeCandidate {
                resolution,
                loss,
                setting,
                reach,
            }) = self.bake_candidate(function, input)?
            else {
                cost += reads * input_cost;
                continue;
            };
            let decision = worth_baking(&BakeQuestion {
                reads: evaluations * reads,
                cost: input_cost,
                baked_read_cost: baked_read_cost(self.filter),
                loss,
                needs_fragment_stage: false,
                setting,
            });
            self.record(&input.pin, evaluations * reads, input_cost, decision)?;
            cost += reads
                * if decision.baked {
                    baked_read_cost(self.filter)
                } else {
                    input_cost
                };
            decisions.push(InputDecision {
                input: input.id.clone(),
                reads,
                decision,
                resolution,
                reach,
            });
        }
        Ok((cost, decisions))
    }

    /// Whether what is wired into the input `input` of `function` may be read baked, as what its
    /// switch says: code computing a function of a grid (`GridShape`), read as wired. With it, the
    /// size its bake would take where it loses no detail: for a function of one float, a row as
    /// wide as its reader's grid; the resolution code reading textures reads it over, where its
    /// reader's points are that grid; else its reader's grid, over the frame grown by as far as
    /// the input's `bounds` say it is read from its point. `None` where a bake could magnify, or
    /// cover less than is read: read anywhere, or as far as a function wired into an input says.
    /// A row is never known to cover the arguments it is read at.
    fn bake_candidate(
        &mut self,
        function: &HirValueFunction,
        input: &ValueFunctionInput,
    ) -> Result<Option<BakeCandidate>> {
        if input.application != Application::Direct {
            return Ok(None);
        }
        let Some(setting) = self.bake_setting_of(&input.pin, &input.reads)? else {
            return Ok(None);
        };
        let reads_as_a_texture = (function.texture_reading_code())
            .is_some_and(|code| (code.reads().iter()).any(|read| read.function_input == input.id));
        let row = GridShape::of_function(&input.reads.form)? == GridShape::Texture1D;
        let (resolution, reach) = if row {
            (self.reader.resolution, BakeReach::AtItsPoints)
        } else if reads_as_a_texture {
            let size = texture_read_size(self.graph, &input.pin)?;
            let reader = self.reader.resolution.map(|resolution| resolution.address);
            (
                (reader == Some(size.address)).then_some(size),
                BakeReach::AtItsPoints,
            )
        } else {
            match BakeReach::of_bounds(self.graph, function, input)? {
                BakeReach::Anywhere => (None, BakeReach::Anywhere),
                reach => (self.reader.resolution, reach),
            }
        };
        Ok(Some(BakeCandidate {
            loss: bake_loss(&input.reads, resolution.as_ref())?,
            resolution,
            setting,
            reach,
        }))
    }

    /// Records `decision` of the function wired into `pin`, read `reads` times per point of the
    /// reader at `cost` an evaluation (`IrGraph::record_bake`).
    fn record(
        &mut self,
        pin: &InputPin<TypedAtConstruction>,
        reads: f64,
        cost: f64,
        decision: BakeDecision,
    ) -> Result<()> {
        let producer = pin.require_producer()?.address;
        self.graph.record_bake(producer, reads, cost, decision);
        Ok(())
    }

    /// The switch of the code wired into `pin`, read as `read`, where it may be read baked: a
    /// function of a grid (`GridShape`) computed by code.
    fn bake_setting_of(
        &self,
        pin: &InputPin<TypedAtConstruction>,
        read: &ValueFunctionType,
    ) -> Result<Option<BakeSetting>> {
        if GridShape::of_function(&read.form).is_err() {
            return Ok(None);
        }
        bake_setting_wired_into(self.graph, pin)
    }

    /// A pin reading `producer`, a function read as `read`, through a `HirStored` of it baked at
    /// `resolution` - the render size where none is given - over the frame grown by `reach`, added
    /// to the graph, labelled `label`.
    fn read_baked(
        &mut self,
        producer: OutputPin<TypedAtConstruction>,
        read: &ValueFunctionType,
        resolution: Option<OutputPin<DtyImageSize>>,
        reach: &BakeReach,
        label: String,
    ) -> Result<InputPin<TypedAtConstruction>> {
        let resolution = match resolution {
            Some(resolution) => resolution,
            None => self.graph.render_size(),
        };
        let mut storage = StorageRequirement::new(
            self.filter.storage_formats(),
            ResolutionSource::FromInput(SlotId::new(HirStored::RESOLUTION)?),
        );
        storage.dilation = match reach {
            BakeReach::AtItsPoints => Dilation::AtItsPoints,
            BakeReach::By { .. } => Dilation::FromInput(SlotId::new(HirStored::DILATION)?),
            BakeReach::Anywhere => Dilation::Unbounded,
        };
        let image_type = DataType::Slot(SlotType::Leaf(read.leaf_type()));
        let mut stored = HirStored::new(image_type, AcceptedEncodings::Any, storage)?;
        stored.label = Some(label);
        stored.image.connect(producer)?;
        (stored.resolution.as_mut())
            .internal_context("a bake at a resolution from its input has none")?
            .connect(resolution);
        if let (BakeReach::By { expression, values }, Some(pin)) = (reach, stored.dilation.as_mut())
        {
            let value_of = |name: &str| {
                (values.iter().find(|(id, _)| id == name))
                    .map(|(_, value)| value.clone())
                    .with_internal_context(|| format!("a dilation reads `{name}`, never given"))
            };
            // One texel of the bake, in the scene's units.
            let footprint = |graph: &mut IrGraph| -> Result<OutputPin<DtyNumber>> {
                let mut split = HirSplitImageSize::new();
                split.size.connect(resolution);
                let split = graph.add_node(split);
                let mut texel = HirMathExpression::new("2.0 / {height}");
                texel.input_pin("height")?.connect(split.height)?;
                Ok(graph.add_node(texel))
            };
            pin.connect(add_dilation_expression(
                self.graph, expression, &value_of, &footprint,
            )?);
        }
        let baked = self.graph.add_node(stored);
        let mut reading = InputPin::new_typed("baked", read.pin_type());
        reading.connect(baked)?;
        Ok(reading)
    }

    /// The leaf holding the space `function` computes a colour in, where known only at runtime:
    /// the one its output names - else, called by the domain rule, the one the function wired
    /// there is read in, the one it is computed in, its producer naming it. `bound_functions` are
    /// the calls of its inputs ([`Self::call_inputs`]).
    fn computed_space_leaf(
        &self,
        function: &HirValueFunction,
        spaces: &NamedSpaces,
        bound_functions: &[(String, usize)],
    ) -> Result<Option<usize>> {
        let Some(domain) = function.domain_input() else {
            return spaces.leaf_of(function.computed_space());
        };
        let index = (bound_functions.iter())
            .find_map(|(id, index)| (*id == domain.id.as_str()).then_some(*index))
            .with_internal_context(|| format!("nothing is called for the input `{}`", domain.id))?;
        Ok((self.calls.get(index))
            .with_internal_context(|| format!("no call {index}"))?
            .spaces()
            .read)
    }

    /// The leaf holding each input of `function` naming the space a colour of it is in, known
    /// only at runtime: a value, read as the number of its option. A space computed by a function
    /// is unsupported.
    fn named_spaces(&mut self, function: &HirValueFunction) -> Result<NamedSpaces> {
        let named = (function
            .inputs
            .iter()
            .filter_map(|input| input.space.as_ref()))
        .chain(
            function
                .tables
                .iter()
                .filter_map(|table| table.space.as_ref()),
        )
        .chain(function.computed_space());
        let mut leaves: Vec<(SlotId, usize)> = Vec::new();
        for space in named {
            if leaves.iter().any(|(id, _)| id == space) {
                continue;
            }
            let input = (function.inputs.iter().find(|input| input.id == *space))
                .with_internal_context(|| format!("no input `{space}` names a colour space"))?;
            let index = self.call(&input.pin, &input.reads, ImageReading::OfTheScene, None, 1.)?;
            let Some(Called::Constant { leaf, .. }) = self.calls.get(index) else {
                return Err(unsupported_error!(
                    "a colour space computed by a function: wire a value into `{space}`"
                ));
            };
            leaves.push((space.clone(), *leaf));
        }
        Ok(NamedSpaces(leaves))
    }

    /// The root of `captured`'s code read as `read`, every call before it added: each of its
    /// leaves a leaf of this shader, fed by what is wired into its capture of that index, an image
    /// read as this shader's filter reads one.
    fn splice(
        &mut self,
        captured: &HirCapturedFunction,
        read: &ValueFunctionType,
        reading: ImageReading,
        read_space: Option<usize>,
    ) -> Result<Called> {
        let code = captured.code();
        let (root, before) = (code.calls.split_last())
            .with_internal_context(|| "a captured function of no code".to_owned())?;
        // A function that is an image is read past its edge, and its texels filtered, as its
        // reader reads it.
        let root = match root.clone() {
            Called::Sample {
                leaf,
                read,
                sampled,
                spaces,
                ..
            } => Called::Sample {
                leaf,
                read,
                reading,
                sampled,
                spaces,
            },
            called @ (Called::Code { .. } | Called::Constant { .. }) => called,
        };
        let sample_reading = |is_its: &dyn Fn(usize, Sampled) -> bool| {
            (before.iter().chain([&root])).find_map(|called| match called {
                Called::Sample {
                    leaf,
                    reading,
                    sampled,
                    ..
                } if is_its(*leaf, *sampled) => Some((*sampled, *reading)),
                _ => None,
            })
        };
        // A capture before the one at `index`, already moved.
        let moved_before = |leaves: &[usize], capture: usize, index: usize, what: &str| {
            leaves.get(capture).copied().with_internal_context(|| {
                format!("the space of the {what} {index} is no capture before them")
            })
        };
        let root_flags = match root {
            Called::Sample {
                sampled: Sampled::AtRuntime { flags },
                ..
            } => Some(flags),
            Called::Sample { .. } | Called::Code { .. } | Called::Constant { .. } => None,
        };
        let mut leaves = Vec::with_capacity(code.capture_kinds.len());
        for (index, (kind, pin)) in (code.capture_kinds.iter().zip(&captured.captures)).enumerate()
        {
            let producer = pin.require_producer()?;
            let (kind, name_prefix) = match kind {
                LeafKind::Value { .. } => (kind.clone(), "value"),
                LeafKind::Rows { layout, space } => {
                    let space = space
                        .map(|space| moved_before(&leaves, space, index, "rows"))
                        .transpose()?;
                    let layout = layout.clone();
                    (LeafKind::Rows { layout, space }, "rows")
                }
                LeafKind::ConversionFlags { to, space, .. } => {
                    let (_, reading) = sample_reading(&|_, sampled| {
                        sampled == Sampled::AtRuntime { flags: index }
                    })
                    .with_internal_context(|| format!("no call converts by the flags {index}"))?;
                    // The root's, sampled as its image arrives, convert into what its new reader
                    // reads, in the space its leaf `read_space` holds.
                    let (to, space) = if root_flags == Some(index) {
                        (read.encoding, read_space)
                    } else {
                        let space = space
                            .map(|space| moved_before(&leaves, space, index, "flags"))
                            .transpose()?;
                        (*to, space)
                    };
                    let kind = LeafKind::ConversionFlags {
                        to,
                        space,
                        filtering: flags_filtering(self.filter, reading),
                    };
                    (kind, "flags")
                }
                LeafKind::Image(_) => {
                    let (sampled, reading) = sample_reading(&|leaf, _| leaf == index)
                        .with_internal_context(|| format!("no call samples the image {index}"))?;
                    let accepts = match sampled {
                        Sampled::Known(encoding) => sampled_accepts(self.filter, encoding, reading),
                        Sampled::AtRuntime { .. } => AcceptedEncodings::Any,
                    };
                    (LeafKind::Image(accepts), "image")
                }
            };
            leaves.push(self.leaf(producer, kind, name_prefix));
        }
        let offset = self.calls.len();
        for called in before {
            self.calls.push(called.clone().reindexed(offset, &leaves)?);
        }
        let mut root = root.reindexed(offset, &leaves)?;
        *root.read_type_mut() = read.clone();
        root.spaces_mut().read = read_space;
        Ok(root)
    }

    /// The index of the leaf `producer` read as `kind`: one producer wired into several inputs,
    /// read alike, is one leaf.
    fn leaf(
        &mut self,
        producer: OutputPin<TypedAtConstruction>,
        kind: LeafKind,
        name_prefix: &str,
    ) -> usize {
        let existing = (self.leaves.iter())
            .position(|leaf| leaf.producer.address == producer.address && leaf.kind == kind);
        if let Some(index) = existing {
            return index;
        }
        let index = self.leaves.len();
        self.leaves.push(FunctionLeaf {
            name: LeafName(format!("{name_prefix}_{index}")),
            producer,
            kind,
        });
        index
    }
}

/// The function of `called`, its parts added, `parts` holding the function of each one before it
/// in `FunctionShader::calls`, its leaves read as `names` says; and for a ValueFunction, the part
/// of its own code.
fn add_part(
    composer: &mut WgslComposer,
    called: &Called,
    parts: &[PartFunction],
    shader: &FunctionShader,
    names: &LeafNames,
) -> Result<PartFunction> {
    // The WGSL expression of the number of the option of the `ColorSpace` Enum each leaf holds.
    let space_expression = |leaf: Option<usize>| {
        leaf.map(|leaf| {
            (shader.leaves.get(leaf))
                .with_internal_context(|| format!("no leaf {leaf}"))
                .map(|leaf| format!("{}.{}", names.uniform_variable, names.binding(&leaf.name)))
        })
        .transpose()
    };
    let spaces = called.spaces();
    let (computed_space, read_space) = (
        space_expression(spaces.computed)?,
        space_expression(spaces.read)?,
    );
    let runtime_spaces = RuntimeSpaces {
        from: computed_space.as_deref(),
        to: read_space.as_deref(),
    };
    match called {
        Called::Code {
            function,
            bound_functions,
            read,
            tables,
            ..
        } => {
            let bound = (bound_functions.iter())
                .map(|(id, index)| Ok((id.clone(), part_of(parts, *index)?)))
                .collect::<Result<Vec<_>>>()?;
            let mut accessors = function.add_option_constants(composer)?;
            for (table, leaf) in tables {
                let leaf = (shader.leaves.get(*leaf))
                    .with_internal_context(|| format!("no leaf {leaf}"))?;
                accessors.extend(table.add_accessors(composer, &names.binding(&leaf.name), "")?);
            }
            if let Some(code) = function.texture_reading_code() {
                // Each read implemented over what is wired into its inputs.
                let part_bound_to = |id: &SlotId| {
                    (bound_functions.iter())
                        .find(|(bound, _)| bound == id.as_str())
                        .with_internal_context(|| format!("nothing is bound to the input `{id}`"))
                        .and_then(|(_, index)| Ok((*index, part_of(parts, *index)?)))
                };
                let item = add_texture_reading_part(composer, code, |_, read| {
                    let (wired, root) = part_bound_to(&read.function_input)?;
                    let (_, size) = part_bound_to(&read.size_input)?;
                    let sampled_region = (shader.sampled_binding_of(wired, names)).map(|texture| {
                        SampledRegion::of(&texture, names.uniform_variable, shader.filter)
                    });
                    Ok(ReadAdapters {
                        root,
                        size,
                        sampled_region,
                    })
                })?;
                accessors.push((code.function().to_owned(), item));
            }
            let main = add_placed_function(composer, function, &bound, &accessors)?;
            read_as(composer, function, main, read, runtime_spaces)
        }
        Called::Constant { leaf, read, .. } => {
            let leaf =
                (shader.leaves.get(*leaf)).with_internal_context(|| format!("no leaf {leaf}"))?;
            let body = format!(
                "return {}.{};",
                names.uniform_variable,
                names.binding(&leaf.name)
            );
            let LeafKind::Value { encoding, .. } = leaf.kind else {
                return Err(internal_error!("the constant `{}` is no value", leaf.name));
            };
            let held = ValueFunctionType {
                encoding: encoding.into(),
                form: read.form.clone(),
            };
            let part = add_leaf_function(composer, &held, "constant", "", &body)?;
            converted(composer, part, held.encoding, read, runtime_spaces)
        }
        Called::Sample {
            leaf,
            read,
            reading,
            sampled,
            ..
        } => {
            let leaf =
                (shader.leaves.get(*leaf)).with_internal_context(|| format!("no leaf {leaf}"))?;
            let texture = names.binding(&leaf.name);
            let span = ImageSpanNames::of(&texture, shader.filter);
            match sampled {
                Sampled::Known(encoding) => {
                    let (constants, body) = sample_body_wgsl(
                        &texture,
                        &span,
                        names.uniform_variable,
                        &SampledTexels::Encoded(encoding),
                        *reading,
                        GridShape::of_function(&read.form)?,
                    )?;
                    let held = ValueFunctionType {
                        encoding: (*encoding).into(),
                        form: read.form.clone(),
                    };
                    let part = add_leaf_function(composer, &held, "sample", &constants, &body)?;
                    converted(composer, part, held.encoding, read, runtime_spaces)
                }
                // Converted into what it is read in by the flags computed for it.
                Sampled::AtRuntime { flags } => {
                    let flags_leaf = (shader.leaves.get(*flags))
                        .with_internal_context(|| format!("no leaf {flags}"))?;
                    let LeafKind::ConversionFlags { filtering, .. } = flags_leaf.kind else {
                        return Err(internal_error!("the leaf {flags} holds no flags"));
                    };
                    let flags = format!(
                        "bitcast<vec2<u32>>({}.{})",
                        names.uniform_variable,
                        names.binding(&flags_leaf.name)
                    );
                    let (constants, body) = sample_body_wgsl(
                        &texture,
                        &span,
                        names.uniform_variable,
                        &SampledTexels::ConvertedByFlags {
                            flags: &flags,
                            filtering,
                            read: &read.encoding,
                        },
                        *reading,
                        GridShape::of_function(&read.form)?,
                    )?;
                    let by_flags = composer
                        .add_part(converted_by_flags_wgsl(), &[], &CodeEnvironment::none())?
                        .function("converted_by_flags")?;
                    let function = constants + &read.wgsl_function("sample", &body)?;
                    composer
                        .add_part(
                            &function,
                            &[("converted_by_flags".to_owned(), by_flags.into())],
                            &CodeEnvironment::none(),
                        )?
                        .function("sample")
                }
            }
        }
    }
}

/// A function `name` of `read`, of body `body`, added to `composer` as a part of its own after
/// `items`, the WGSL items its body reads.
fn add_leaf_function(
    composer: &mut WgslComposer,
    read: &ValueFunctionType,
    name: &str,
    items: &str,
    body: &str,
) -> Result<PartFunction> {
    let function = items.to_owned() + &read.wgsl_function(name, body)?;
    let part = composer.add_part(&function, &[], &CodeEnvironment::none())?;
    part.function(name)
}

/// What an image sampled as `encoding` is bound as, filtered by `filter`, read as `reading` says:
/// weighting its texels by their alpha, the hand filter premultiplies each texel itself, and a
/// hardware sampler filters what it is given. An image read as a texture is bound in the encoding
/// it is read in.
// TODO(Color) a hardware sampler blends an sRGB-encoded image's colours in sRGB, not in linear
// light: to settle with the conversions in files (the plan's step 8).
fn sampled_accepts(
    filter: ImageFilter,
    encoding: Encoding,
    reading: ImageReading,
) -> AcceptedEncodings {
    match (filter, reading) {
        (ImageFilter::Hardware, ImageReading::OfTheScene) => {
            AcceptedEncodings::only(premultiplied(encoding))
        }
        (ImageFilter::ByHand, ImageReading::OfTheScene) | (_, ImageReading::AsATexture) => {
            AcceptedEncodings::only(encoding)
        }
    }
}

/// Where a shader filtering by `filter` an image it reads as `reading` says, sampled as it arrives,
/// filters the texels it converts by flags: by hand only where it weighs them by their alpha, as
/// a texel premultiplied first; else as stored.
// TODO(Color) a hardware sampler blends the texels of an image sampled as it arrives as they are
// stored, a straight one's transparent colours bleeding into its neighbours: a sampler reading
// such an image as an image of the scene would need it premultiplied first, in its own space.
fn flags_filtering(filter: ImageFilter, reading: ImageReading) -> FlagsFiltering {
    match (filter, reading) {
        (ImageFilter::ByHand, ImageReading::OfTheScene) => FlagsFiltering::ByHand,
        (ImageFilter::Hardware, ImageReading::OfTheScene) | (_, ImageReading::AsATexture) => {
            FlagsFiltering::AsStored
        }
    }
}

fn part_of(parts: &[PartFunction], index: usize) -> Result<PartFunction> {
    (parts.get(index).copied())
        .with_internal_context(|| format!("the function {index} calls one added after it"))
}
