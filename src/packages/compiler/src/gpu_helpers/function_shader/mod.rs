//! A ValueFunction and every one it calls, composed into the parts of a shader its caller
//! composes: the single values it reads are uniform fields, and the ImageData it reads textures,
//! which the caller declares in its prelude where it binds the rest of its shader's resources
//! (`FunctionLeaf`).

mod bake_plan;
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
pub(crate) use value_read::{encoding_read_as, is_read_as, subtype_read_as_colour};

use super::texture_reading::{
    CapturedTexture, ReadAdapters, SampledRegion, add_texture_reading_part, texture_read_size,
};
use super::{HirConstantSampler, NO_ANISOTROPY, TextureReads, UniformFields, enum_position_pin};
use crate::BakeSetting;
use crate::FRAME_WGSL;
use crate::bakes::add_dilation_expression;
use crate::convert::bake_at_the_texels_of;
use crate::encodings::{ProducedEncodings, produced_encoding};
use crate::gpu_helpers::HirBake;
use crate::hir_graph::GraphBuilder;
use crate::ir::HirStored;
use crate::ir::value_conversion_wgsl;
use crate::ir::{
    HirCapturedFunction, HirConstant, HirConversionFlags, HirMathExpression, HirReadImageSpan,
    HirRegionCorners, HirSplitImageSize, HirValueFunction, IrGraph, IrNode, RowLayout,
    TextureAccess, TextureReadingCode, ValueFunctionTable, ValueFunctionType, output_spec,
};
use crate::pin::{
    InputPin, InputPinGroup, OutputPin, OutputPinAddress, PinType, TypedAtConstruction,
};
use crate::table::HirPackTable;
use crate::uniform_field::wgsl_type_of;
use crate::wgsl_composer::{
    BindingNames, CodeEnvironment, ComposedShader, PartFunction, WgslComposer, WrittenNames,
};
use bake_plan::{BakePlan, BakeReach, Reading};
use glam::DVec2;
use runtime::NodeId;
use runtime::gpu::texel_conversion::{converted_by_flags_wgsl, encoding_conversion_wgsl};
use runtime::operations::prelude::{
    DataType, DtyImageSize, DtyNumber, FlagsFiltering, MipmapMode, Outside, SamplerAddressModes,
    SamplerFilter,
};

use slots::pixels_per_scene_unit;
use slots::prelude::NumberValue;
use slots::{
    AcceptedEncodings, AlphaEncoding, Application, Bounds, CodeEncoding, Dilation, Encoding,
    GridShape,
    RadianceToColor, ResolutionSource, SampleType, SlotId, SlotType, StorageFormats,
    StorageRequirement, ValueType,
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
/// The uniform fields a pass drawing a ValueFunction holds its ImageData's size in, in pixels.
pub(crate) const WIDTH_FIELD: &str = "width_in_pixels";
pub(crate) const HEIGHT_FIELD: &str = "height_in_pixels";
/// The module declaring the footprint, `builtin::footprint` ([`FOOTPRINT_IMPORTS`]).
pub(crate) const FOOTPRINT_MODULE: &str = "footprint";
/// The private variable of [`FOOTPRINT_MODULE`] holding the footprint, which an entry point sets.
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

/// The imports making the footprint's functions (`builtin::footprint`) items of a prelude, which
/// therefore begins with them: any ValueFunction reads it without an import, through
/// `footprint()` or `footprint_per_axis()`, and an entry point sets it ([`set_footprint_wgsl`])
/// before it calls one. See `321-Function Inputs in Particle Kernels.md`.
pub(crate) const FOOTPRINT_IMPORTS: &str =
    "import builtin::footprint::{footprint, footprint_per_axis};\n";

/// The statement an entry point sets the footprint with, `per_axis` a `vec2f` expression of its
/// extent along each axis, before anything reads it.
pub(crate) fn set_footprint_wgsl(written: &WrittenNames, per_axis: &str) -> Result<String> {
    Ok(format!("{} = {per_axis};", footprint_variable(written)?))
}

/// The variable an entry point sets the footprint in, as `written` names it.
pub(crate) fn footprint_variable<'a>(written: &'a WrittenNames) -> Result<&'a str> {
    written.builtin_item(FOOTPRINT_MODULE, FOOTPRINT_VARIABLE)
}

/// [`set_footprint_wgsl`] in a fragment entry point, `point` the 2D point it evaluates: the
/// pixel's extent, measured by derivatives.
pub(crate) fn fragment_footprint_wgsl(written: &WrittenNames, point: &str) -> Result<String> {
    set_footprint_wgsl(written, &format!("fwidth({point})"))
}

/// What converting a value between encodings, or on a function's wire, calls, which the prelude
/// of a shader composing a [`FunctionShader`] declares beside the footprint
/// ([`FOOTPRINT_IMPORTS`]); compacted away when nothing calls it.
pub(crate) fn conversions_wgsl() -> &'static str {
    static WGSL: LazyLock<String> =
        LazyLock::new(|| encoding_conversion_wgsl().to_owned() + value_conversion_wgsl());
    &WGSL
}

/// How a consumer composing a function filters the ImageData it samples (`sample.rs`)
/// between their texels: by hand by default, measured as fast
/// (`321-Function Inputs in Particle Kernels.md`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ImageFilter {
    /// A hardware sampler: one fetch, but its bilinear fraction is quantized with vendor-specific
    /// precision, so its values differ slightly from one GPU to the next. It filters what it is
    /// given, so it reads the ImageData in premultiplied light, which a conversion pass makes
    /// first.
    Hardware,
    /// Four `textureLoad`s mixed in the shader (`runtime::gpu::bilinear_filter`): the same values
    /// on every GPU (`284-Image Inputs and Image Pixels.md`), each texel premultiplied in
    /// the filter.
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
    /// How each ImageData it samples is filtered: its consumer's choice.
    filter: ImageFilter,
    /// The UiNode that placed the outermost call whose returned function it composes: what an
    /// IrNode drawing it serves (`IrGraph::placing_for`), the code it composes from other
    /// UiNodes counted there.
    returned_by: Option<NodeId>,
    /// The filter of the sampler clamping to its edge through which code reading the root, an
    /// ImageData, as a texture of its own samples it ([`Self::read_as_its_texture`]).
    root_edge_sampler: Option<SamplerFilter>,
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

    /// What each part of the input passing each capture across a call accepts: an ImageData what
    /// its sampling reads, any other as it arrives - a value is converted where it is written into
    /// a uniform field, a Table packed as it is.
    pub(crate) fn capture_accepts(&self) -> Vec<AcceptedEncodings> {
        (self.capture_kinds.iter())
            .map(|kind| match kind {
                LeafKind::ImageData(accepts) => accepts.clone(),
                LeafKind::Value { .. }
                | LeafKind::Rows { .. }
                | LeafKind::ConversionFlags { .. } => AcceptedEncodings::Any,
            })
            .collect()
    }

    pub(crate) fn key(&self) -> u64 {
        self.key
    }

    /// The capture whose geometry reading its root as a texture follows
    /// ([`source_image_data_of`]).
    pub(crate) fn source_capture(&self) -> Option<usize> {
        source_leaf_of(&self.calls, self.calls.len().checked_sub(1)?)
    }
}

/// The leaf of the ImageData whose geometry reading `calls[index]` as a texture follows: the one it
/// samples, or the one the input it computes at each point from alone samples.
fn source_leaf_of(calls: &[Called], index: usize) -> Option<usize> {
    match calls.get(index)? {
        Called::Code {
            function,
            bound_functions,
            ..
        } => {
            let id = &function.pointwise_of()?.id;
            let (_, input) = (bound_functions.iter()).find(|(bound, _)| bound == id.as_str())?;
            source_leaf_of(calls, *input)
        }
        Called::Sample { leaf, .. } => Some(*leaf),
        Called::Constant { .. } => None,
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
    /// An ImageData sampled as a function (`Called::Sample`): a `texture_2d<f32>` accepting this,
    /// with how its ImageData spans the frame ([`LeafBindingKind::Texture`]).
    ImageData(AcceptedEncodings),
    /// A Table's rows packed into one buffer of 32-bit words as this lays them out
    /// (`HirPackTable`), read through accessors: a read-only storage `array<u32>`. Its producer is
    /// the Table, packed by the pass binding it, so only a Table ever crosses a call.
    Rows {
        layout: RowLayout,
        /// The leaf holding the `ColorSpace` option its colour members read in a space known
        /// only at runtime are packed in.
        space: Option<usize>,
    },
    /// The flags converting the texels of an ImageData whose encoding is known only at runtime -
    /// its producer - into `to` (`HirConversionFlags`), in the `ColorSpace` option the leaf `space`
    /// holds where `to`'s space is known only at runtime: a field of the caller's uniform block, a
    /// `vec2<i32>` whose bits are the flags.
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
    /// reads of how its ImageData spans the frame, named as `span` says ([`bind_image_span`]).
    Texture {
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
    /// A field of the uniform block holding the flags converting the leaf's producer, an ImageData,
    /// into `to` ([`LeafKind::ConversionFlags`]), computed in `graph` (`HirConversionFlags`).
    ConversionFlags {
        to: &'a CodeEncoding,
        space: Option<&'a FunctionLeaf>,
        filtering: FlagsFiltering,
    },
}

/// The names a shader reading an ImageData as a function gives what it reads of how the ImageData
/// spans the frame (`HirReadImageSpan`):
/// - the uniform fields of its region's corners, `vec2f`s;
/// - the uniform field of what it is outside that region, the `i32` position of its [`Outside`]
///   option;
/// - where the hardware filters it, its sampler, wrapping as that option says;
/// - where code reads it as a texture of its own (`TextureAccess::ReadFunctionsAndTexture`), the
///   samplers that code samples it through, clamping to its edge, one per filter it reads with.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ImageSpanNames {
    pub(crate) region_min: String,
    pub(crate) region_max: String,
    pub(crate) outside: String,
    pub(crate) sampler: Option<String>,
    pub(crate) edge_samplers: Vec<(SamplerFilter, String)>,
}

impl ImageSpanNames {
    /// As a shader declares them for an ImageData bound as `texture`, filtered as `filter` says,
    /// with no sampler clamping to its edge.
    pub(crate) fn of(texture: &str, filter: ImageFilter) -> Self {
        Self {
            region_min: format!("{texture}_region_min"),
            region_max: format!("{texture}_region_max"),
            outside: format!("{texture}_outside"),
            sampler: match filter {
                ImageFilter::Hardware => Some(format!("{texture}_sampler")),
                ImageFilter::ByHand => None,
            },
            edge_samplers: Vec::new(),
        }
    }

    /// The sampler of an ImageData bound as `texture` clamping to its edge, filtering as `filter`
    /// says.
    pub(crate) fn edge_sampler(texture: &str, filter: SamplerFilter) -> String {
        let filter = match filter {
            SamplerFilter::Nearest => "nearest",
            SamplerFilter::Linear => "linear",
        };
        format!("{texture}_edge_{filter}")
    }

    /// Its uniform fields, each with its WGSL type.
    pub(crate) fn fields(&self) -> [(&str, &str); 3] {
        [
            (&self.region_min, "vec2f"),
            (&self.region_max, "vec2f"),
            (&self.outside, "i32"),
        ]
    }

    /// Its samplers.
    pub(crate) fn samplers(&self) -> impl Iterator<Item = &String> {
        (self.sampler.iter()).chain(self.edge_samplers.iter().map(|(_, sampler)| sampler))
    }

    /// Each renamed as a composed shader writes it: a field by `field`, a sampler by `binding`.
    pub(crate) fn written(
        &self,
        field: impl Fn(&str) -> Result<String>,
        binding: impl Fn(&str) -> Result<String>,
    ) -> Result<Self> {
        Ok(Self {
            region_min: field(&self.region_min)?,
            region_max: field(&self.region_max)?,
            outside: field(&self.outside)?,
            sampler: self.sampler.as_deref().map(&binding).transpose()?,
            edge_samplers: (self.edge_samplers.iter())
                .map(|(filter, sampler)| Ok((*filter, binding(sampler)?)))
                .collect::<Result<_>>()?,
        })
    }
}

/// Plugs what a shader reads of how `image` spans the frame into `pass`'s pins named as `names`
/// says - each as the shader writes it - read from the ImageData (`HirReadImageSpan`) where the
/// pass binds it, so it never crosses a call: its region's corners, what it is outside it, a
/// linear sampler wrapping as that says, and its samplers clamping to its edge.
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
    for (filter, sampler) in &names.edge_samplers {
        let clamped = HirConstantSampler::new(
            *filter,
            MipmapMode::Off,
            NO_ANISOTROPY,
            SamplerAddressModes::default(),
        );
        pass.input_pin(sampler)?.connect(graph.add_node(clamped))?;
    }
    Ok(())
}

/// How the parts of a [`FunctionShader`] read its leaves from its caller's prelude: a value as
/// `<uniform_variable>.<binding>`, an ImageData's texture (and sampler) as `<binding>`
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
    /// The ImageData of the leaf at this index, sampled at the 2D position its caller passes,
    /// filtered as the shader's consumer chooses (`sample.rs`), read as its reader reads it.
    Sample {
        leaf: usize,
        read: ValueFunctionType,
        reading: ImageReading,
        sampled: Sampled,
        spaces: SpaceLeaves,
    },
}

/// What the texels of an ImageData a function samples are in, then converted into what its reader
/// reads.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Sampled {
    /// This encoding, known when compiling: converted by code written for it.
    Known(Encoding),
    /// The ImageData's own, known only at runtime: converted by the flags the leaf at this index
    /// holds ([`LeafKind::ConversionFlags`]), computed then from the ImageData's `Stored`.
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
    /// value, called as a constant function of it, or an ImageData, sampled as a function of a 2D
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

    /// [`Self::of`], an ImageData wired straight into `pin` read as `reading` says. An ImageData
    /// read through the read functions of code reading it as a texture is read as its convention
    /// says ([`ImageReading::AsATexture`]).
    pub(crate) fn read_as(
        graph: &mut IrGraph,
        pin: &InputPin<TypedAtConstruction>,
        read: &ValueFunctionType,
        filter: ImageFilter,
        reading: ImageReading,
        reader: &BakeReader,
    ) -> Result<Self> {
        let plan = BakePlan::of(graph, reader, filter, pin, read)?;
        let mut calls = Calls {
            graph,
            filter,
            reader,
            plan,
            calls: Vec::new(),
            resolved: HashMap::new(),
            leaves: Vec::new(),
            returned_by: None,
        };
        let baked_root =
            calls.read_baked_where_decided(&Reading::Root, pin, read, "a function read baked")?;
        let pin = baked_root.as_ref().unwrap_or(pin);
        let root = calls.call(pin, read, reading, None)?;
        Ok(calls.into_function_shader(root, None))
    }

    /// [`Self::read_as`], read by code reading what is wired into `pin` as a texture of its own
    /// too (`TextureAccess::ReadFunctionsAndTexture`): an ImageData, what is wired baked into one
    /// where it is none ([`Calls::baked_as_a_texture`]), sampled as a texture is, and through a
    /// sampler clamping to its edge filtering as `texture_filter` says
    /// ([`Self::sampled_texture_binding`]).
    pub(crate) fn read_as_its_texture(
        graph: &mut IrGraph,
        pin: &InputPin<TypedAtConstruction>,
        read: &ValueFunctionType,
        filter: ImageFilter,
        texture_filter: SamplerFilter,
        reader: &BakeReader,
    ) -> Result<Self> {
        let plan = BakePlan::of(graph, reader, filter, pin, read)?;
        let mut calls = Calls {
            graph,
            filter,
            reader,
            plan,
            calls: Vec::new(),
            resolved: HashMap::new(),
            leaves: Vec::new(),
            returned_by: None,
        };
        let baked_root = calls.baked_as_a_texture(pin, read, "a function read as a texture")?;
        let pin = baked_root.as_ref().unwrap_or(pin);
        let root = calls.call(pin, read, ImageReading::AsATexture, None)?;
        Ok(calls.into_function_shader(root, Some(texture_filter)))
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

    /// How it filters the ImageData it samples.
    pub(crate) fn filter(&self) -> ImageFilter {
        self.filter
    }

    /// Its root's function, its parts added to `composer`, whose prelude declares its leaves as
    /// `names` says, the footprint ([`FOOTPRINT_IMPORTS`]), [`conversions_wgsl`] and the frame's
    /// functions ([`FRAME_WGSL`]), which an ImageData read calls.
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
    /// around them, its constants and its ImageData reads (`textureSampleLevel`), never does. A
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

    /// The texture of the ImageData it is, when it is one sampled
    /// ([`sampled_image_data_wired_into`]), as `names` names it.
    pub(crate) fn sampled_texture_binding(&self, names: &LeafNames) -> Option<String> {
        self.sampled_binding_of(self.root, names)
    }

    /// The texture of the ImageData the call `index` samples, if it samples one, as `names` names
    /// it.
    fn sampled_binding_of(&self, index: usize, names: &LeafNames) -> Option<String> {
        let Some(Called::Sample { leaf, .. }) = self.calls.get(index) else {
            return None;
        };
        Some(names.binding(&self.leaves.get(*leaf)?.name))
    }

    /// The texture of the ImageData whose region reading the call `index` as a texture follows,
    /// as `names` names it: the one it samples, or the one the input it computes at each point
    /// from alone samples ([`source_image_data_of`]).
    fn source_binding_of(&self, index: usize, names: &LeafNames) -> Option<String> {
        Some(names.binding(&self.leaves.get(source_leaf_of(&self.calls, index)?)?.name))
    }

    /// [`Self::source_binding_of`] its root.
    pub(crate) fn source_texture_binding(&self, names: &LeafNames) -> Option<String> {
        self.source_binding_of(self.root, names)
    }

    /// What a shader composing it declares for its leaves, named as `names` says: a field for a
    /// value, a texture for an ImageData, with how it spans the frame.
    pub(crate) fn bindings(&self, names: &LeafNames) -> Vec<LeafBinding<'_>> {
        let mut bindings = Vec::new();
        for (index, leaf) in self.leaves.iter().enumerate() {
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
                LeafKind::ImageData(accepts) => {
                    let mut span = ImageSpanNames::of(&name, self.filter);
                    span.edge_samplers = (self.edge_sampler_filters(index).into_iter())
                        .map(|filter| (filter, ImageSpanNames::edge_sampler(&name, filter)))
                        .collect();
                    bindings.push(LeafBinding {
                        kind: LeafBindingKind::Texture { accepts, span },
                        name,
                        leaf,
                    });
                }
            }
        }
        bindings
    }

    /// The filters of the samplers clamping to its edge through which code reading the ImageData
    /// of the leaf `leaf` as a texture of its own samples it
    /// (`TextureAccess::ReadFunctionsAndTexture`): code it calls, or the code reading it, where
    /// it is that ImageData ([`Self::read_as_its_texture`]).
    fn edge_sampler_filters(&self, leaf: usize) -> Vec<SamplerFilter> {
        let mut filters = Vec::new();
        if let Some(filter) = self.root_edge_sampler
            && matches!(self.calls.get(self.root), Some(Called::Sample { leaf: sampled, .. }) if *sampled == leaf)
        {
            filters.push(filter);
        }
        for called in &self.calls {
            let Called::Code {
                function,
                bound_functions,
                ..
            } = called
            else {
                continue;
            };
            let Some(code) = function.texture_reading_code() else {
                continue;
            };
            for inputs in code.reads() {
                let read = &inputs.texture_read;
                if read.access == TextureAccess::ReadFunctions || filters.contains(&read.filter) {
                    continue;
                }
                let samples_the_leaf = (bound_functions.iter())
                    .find(|(id, _)| id == inputs.function_input.as_str())
                    .and_then(|(_, index)| self.calls.get(*index))
                    .is_some_and(|wired| {
                        matches!(wired, Called::Sample { leaf: sampled, .. } if *sampled == leaf)
                    });
                if samples_the_leaf {
                    filters.push(read.filter);
                }
            }
        }
        filters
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
                LeafBindingKind::Texture { accepts, .. } => {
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

    /// Plugs `pass`'s pins of its bindings, named as `leaf_names` says, each named after the field
    /// or binding as the shaders write it: a field as `field_names` names it in the uniform block,
    /// declared and fed by its leaf; a texture as `binding_names` names it, fed by its leaf, with
    /// how its ImageData spans the frame read in `graph` ([`bind_image_span`]); rows too, fed by
    /// its Table packed in `graph`.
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
                LeafBindingKind::Texture { span, .. } => {
                    // Compacted away, its sampler too, where no read of it is called: what
                    // spans the frame stays a field of the uniform block.
                    let mut span = span.clone();
                    match binding_names.binding_if_kept(&name) {
                        Some(texture) => {
                            pass.input_pin(texture)?.connect(leaf.producer.clone())?;
                        }
                        None => span.sampler = None,
                    }
                    // Compacted away where the code's own reads sampling through it are never
                    // called.
                    (span.edge_samplers)
                        .retain(|(_, sampler)| binding_names.binding_if_kept(sampler).is_some());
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
                    let space = space.as_ref().map(|space| space.producer.clone());
                    let rows = HirPackTable::of(layout.clone(), leaf.producer.clone(), space)?;
                    let packed = graph.add_node(rows)?;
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
    /// `consumer_fields` (each a name and a WGSL type) and the single values, its ImageData bound
    /// after it, and the entry point `entry` writes, given the written name of the root
    /// function - which sets the footprint ([`set_footprint_wgsl`]). Its leaves are bound as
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
                LeafBindingKind::Texture { span, .. } => {
                    bindings.push(format!("var {name}: texture_2d<f32>;"));
                    for sampler in span.samplers() {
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
    // Its imports first, above every declaration.
    let mut prelude = FOOTPRINT_IMPORTS.to_owned();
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
    Ok(prelude + conversions_wgsl() + FRAME_WGSL)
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

/// What a pin is wired to, as a ValueFunction calls it, borrowed from its graph.
enum Wired<'g> {
    Code(&'g HirValueFunction),
    /// Code that crossed a call, its captures read from its pins.
    Captured(&'g HirCapturedFunction),
    /// A single value, typed as it produces, not as the pin reads it.
    Value(OutputPin<TypedAtConstruction>),
    /// Stored data - an ImageData, a row of texels - sampled as a function of its grid.
    Sample(OutputPin<TypedAtConstruction>),
}

/// The switch of the code wired into `pin` - that of the UiNode a function crossing a call comes
/// from, `Auto` for a ValueFunction of the graph, which no UiNode switches on its own - saying
/// whether a composition reads it baked; `None` for anything but code. `bakes.force`, as the
/// graph's compile took it, overrides it.
pub(crate) fn bake_setting_wired_into(
    graph: &IrGraph,
    pin: &InputPin<TypedAtConstruction>,
) -> Result<Option<BakeSetting>> {
    let address = pin.require_producer()?.address;
    let own = match graph.nodes.get(address.node.0) {
        Some(IrNode::ValueFunction(_)) => BakeSetting::Auto,
        Some(IrNode::CapturedFunction(captured)) => captured.bake_setting,
        _ => return Ok(None),
    };
    Ok(Some(graph.debug_options.forced_bakes.unwrap_or(own)))
}

fn wired_into<'g>(graph: &'g IrGraph, pin: &InputPin<TypedAtConstruction>) -> Result<Wired<'g>> {
    wired_at(graph, pin.require_producer()?.address, &pin.name)
}

/// [`wired_into`] a pin named `pin_name` reading `address`.
fn wired_at<'g>(
    graph: &'g IrGraph,
    address: OutputPinAddress,
    pin_name: &str,
) -> Result<Wired<'g>> {
    let node = (graph.nodes.get(address.node.0))
        .with_internal_context(|| format!("the pin `{pin_name}` reads no IrNode"))?;
    match node {
        IrNode::ValueFunction(function) => return Ok(Wired::Code(function)),
        IrNode::CapturedFunction(captured) => return Ok(Wired::Captured(captured)),
        _ => {}
    }
    let pin_type = output_spec(&graph.nodes, address)?.pin_type;
    let is_texture = pin_type.as_data().is_some_and(DataType::is_texture);
    match pin_type {
        PinType::ValueFunction(_) => Err(unsupported_error!(
            "calling the {pin_type} wired into `{pin_name}`, which no ValueFunction computes"
        )),
        PinType::Data(_) if is_texture => {
            Ok(Wired::Sample(OutputPin::new_typed(address, pin_type)))
        }
        PinType::Data(_) => Ok(Wired::Value(OutputPin::new_typed(address, pin_type))),
    }
}

/// The ImageData wired into `pin`, when what is wired is one sampled - an ImageData, or a function
/// that crossed a call being one - rather than code: what gives a reading of it its resolution.
/// Asks the root only, never resolving the code.
pub(crate) fn sampled_image_data_wired_into(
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

/// The ImageData whose resolution and region a reading of `pin` as a texture follows: the one
/// [`sampled_image_data_wired_into`] it, or into the input of what is wired that the function
/// computes at each point from alone (`HirValueFunction::pointwise_of`, a conversion), so a
/// conversion never moves what it converts.
pub(crate) fn source_image_data_of(
    graph: &IrGraph,
    pin: &InputPin<TypedAtConstruction>,
) -> Result<Option<OutputPin<TypedAtConstruction>>> {
    match wired_into(graph, pin)? {
        Wired::Code(function) => match function.pointwise_of() {
            Some(input) => source_image_data_of(graph, &input.pin),
            None => Ok(None),
        },
        // Crossed a call: its code computed from a capture.
        Wired::Captured(captured) => match captured.code().source_capture() {
            Some(leaf) => {
                let capture = (captured.captures.get(leaf))
                    .with_internal_context(|| format!("no capture {leaf} of a captured image"))?;
                Ok(Some(capture.require_producer()?))
            }
            None => Ok(None),
        },
        Wired::Sample(_) | Wired::Value(_) => sampled_image_data_wired_into(graph, pin),
    }
}

/// The ValueFunctions, single values and ImageData called, resolved as the wiring is walked.
struct Calls<'a> {
    /// Where a function read baked gets its `HirStored`.
    graph: &'a mut IrGraph,
    /// How each ImageData sampled is filtered.
    filter: ImageFilter,
    reader: &'a BakeReader<'a>,
    /// Which functions it reads baked, decided before anything is called.
    plan: BakePlan,
    calls: Vec<Called>,
    /// The index in `calls` of each call: a ValueFunction read along several paths (a diamond) is
    /// resolved once.
    resolved: HashMap<CallKey, usize>,
    leaves: Vec<FunctionLeaf>,
    /// [`FunctionShader::returned_by`].
    returned_by: Option<NodeId>,
}

/// What reads a [`FunctionShader`], as
/// [`worth_baking`](crate::worth_baking::worth_baking) weighs it.
#[derive(Clone, Copy)]
pub(crate) struct BakeReader<'a> {
    pub(crate) points: ReaderPoints<'a>,
    /// How many times it evaluates the function per point.
    pub(crate) evaluations_per_point: f64,
    /// Whether it runs in the fragment stage: where not - a compute kernel - a function needing
    /// it is read baked (`BakeDecision::NeedsFragmentStage`).
    pub(crate) has_fragment_stage: bool,
}

/// The points a [`BakeReader`] evaluates the function at: what a bake it reads is taken at.
#[derive(Clone, Copy)]
pub(crate) enum ReaderPoints<'a> {
    /// The pixels of an ImageData of this size, its footprint one of them: a bake it reads is taken
    /// at this size, as many texels as it has points.
    Grid(OutputPin<DtyImageSize>),
    /// Particles, a function they need baked taken at one texel per footprint of their kernels
    /// (`ResolutionSource::HostFootprint`), so a simulation behaves the same at every output
    /// resolution, over the frame grown as far as the rule calls it from a particle. Nothing is
    /// baked for cost, since a bake could be read finer than its texels.
    Particles(&'a FunctionDilation<'a>),
    /// No grid it knows - code crossing a call, a sprite's pixel: nothing baked for cost; what is
    /// baked anyway taken at the render size.
    Unknown,
}

/// What gives the single value input of an id a `dilate` expression names.
pub(crate) type ValueOf<'a> = &'a dyn Fn(&str) -> Result<OutputPin<TypedAtConstruction>>;

/// How far from a particle's position its rule calls the function wired into one of its inputs:
/// what a bake of that function covers.
pub(crate) struct FunctionDilation<'a> {
    /// As the rule declares it; `None` where it declares nothing, at the position only.
    pub(crate) bounds: Option<&'a Bounds>,
    /// What gives the rule's single value input of an id a `dilate` names.
    pub(crate) value_of: ValueOf<'a>,
}

impl<'a> BakeReader<'a> {
    /// A reader of the function once per pixel of an ImageData of `resolution`, in the fragment
    /// stage.
    pub(crate) fn pixels_of(resolution: OutputPin<DtyImageSize>) -> Self {
        Self {
            points: ReaderPoints::Grid(resolution),
            evaluations_per_point: 1.,
            has_fragment_stage: true,
        }
    }

    /// A reader of the function once per point of no grid it knows, in the fragment stage.
    pub(crate) fn without_grid() -> Self {
        Self {
            points: ReaderPoints::Unknown,
            evaluations_per_point: 1.,
            has_fragment_stage: true,
        }
    }

    /// A particle rule's kernel, reading the function once per particle, as far from it as
    /// `dilation` says.
    pub(crate) fn particle_kernel(dilation: &'a FunctionDilation<'a>) -> Self {
        Self {
            points: ReaderPoints::Particles(dilation),
            evaluations_per_point: 1.,
            has_fragment_stage: false,
        }
    }
}

/// What a call is resolved once for ([`Calls::resolved`]).
#[derive(PartialEq, Eq, Hash)]
struct CallKey {
    producer: OutputPinAddress,
    read: ValueFunctionType,
    /// How an ImageData it is or returns is read; `None` for code and a value, one call however
    /// their reader reads ImageData.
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
    /// What is wired into `pin`, read as `read`, an ImageData it is or returns read as `reading`
    /// says, a colour read in a space known only at runtime in the one the leaf `read_space`
    /// holds - else in the one it is computed in: its index in `calls`, those it calls before it.
    fn call(
        &mut self,
        pin: &InputPin<TypedAtConstruction>,
        read: &ValueFunctionType,
        reading: ImageReading,
        read_space: Option<usize>,
    ) -> Result<usize> {
        let wired = wired_into(self.graph, pin)?;
        // Code and a value are one call however their reader reads ImageData: each ImageData the
        // code reads is read as its own input says.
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
                // Its code kept, spliced in.
                let captured = captured.clone();
                // Walked from the root down: the first is the outermost.
                self.returned_by = self.returned_by.or(captured.returned_by);
                self.splice(&captured, read, reading, read_space)?
            }
            Wired::Code(function) => {
                // Its code kept, called.
                let function = Box::new(function.clone());
                let spaces = self.named_spaces(&function)?;
                let bound_functions = self.call_inputs(&function, key.producer, &spaces)?;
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
                if stored != GridShape::of_function(&read.form) {
                    return Err(unsupported_error!(
                        "reading the {} wired into `{}` as a {}, a function of another grid",
                        image.pin_type(),
                        pin.name,
                        PinType::ValueFunction(read.clone())
                    ));
                }
                let known = match read.encoding {
                    CodeEncoding::Fixed(encoding) => {
                        Some(sampled_encoding(encoding, image.pin_type().data()?))
                    }
                    CodeEncoding::ColorSpaceAtRuntime { .. } => {
                        self.arriving_color_encoding(&image)?
                    }
                };
                let (leaf, sampled) = match known {
                    Some(encoding) => {
                        let accepts = sampled_accepts(self.filter, encoding, reading);
                        let leaf = self.leaf(image, LeafKind::ImageData(accepts), "image");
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
                            self.leaf(image, LeafKind::ImageData(AcceptedEncodings::Any), "image");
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
    /// space it may be read in. `None` for an ImageData whose encoding only its data knows (a file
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

    /// What is wired into each input of `function`, the code `producer` outputs, called as its
    /// code reads it, the colours of one naming a space known only at runtime read in the one
    /// `spaces` holds - read through a bake where the plan says so: each input's id, and its index
    /// in `calls`.
    fn call_inputs(
        &mut self,
        function: &HirValueFunction,
        producer: OutputPinAddress,
        spaces: &NamedSpaces,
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
                let texture_read = (texture_reading.iter())
                    .find(|inputs| inputs.function_input == input.id)
                    .map(|inputs| &inputs.texture_read);
                let input_reading = match texture_read {
                    Some(_) => ImageReading::AsATexture,
                    None => ImageReading::OfTheScene,
                };
                let read_space = spaces.leaf_of(input.space.as_ref())?;
                let reading = Reading::Input(producer, input.id.clone());
                let label = format!("the input `{}` read baked", input.id);
                let read_as_its_texture = texture_read.is_some_and(|texture_read| {
                    texture_read.access != TextureAccess::ReadFunctions
                });
                let baked = if read_as_its_texture {
                    self.baked_as_a_texture(&input.pin, &read, &label)?
                } else {
                    self.read_baked_where_decided(&reading, &input.pin, &read, &label)?
                };
                let pin = baked.as_ref().unwrap_or(&input.pin);
                Ok((
                    input.id.to_string(),
                    self.call(pin, &read, input_reading, read_space)?,
                ))
            })
            .collect()
    }

    /// What is wired into `pin`, which `reading` reads as `read`, read through a bake labelled
    /// `label` where the plan decided so: the pin reading the bake. Where the plan decided it,
    /// either way, its decision is recorded (`IrGraph::record_bake`): only where it is applied.
    fn read_baked_where_decided(
        &mut self,
        reading: &Reading,
        pin: &InputPin<TypedAtConstruction>,
        read: &ValueFunctionType,
        label: &str,
    ) -> Result<Option<InputPin<TypedAtConstruction>>> {
        let producer = pin.require_producer()?;
        let Some((decided, candidate)) = self.plan.of_reading(reading, producer.address) else {
            return Ok(None);
        };
        let (decided, candidate) = (*decided, candidate.clone());
        self.graph.record_bake(
            producer.address,
            decided.evaluations_per_point,
            decided.cost,
            decided.decision,
        )?;
        if !decided.decision.baked() {
            return Ok(None);
        }
        let baked = self.read_baked(
            producer,
            read,
            candidate.resolution,
            &candidate.reach,
            label,
        )?;
        Ok(Some(baked))
    }

    /// What is wired into `pin`, read as `read` by code reading it as a texture of its own, read
    /// through a bake labelled `label` where it is no ImageData: a function computed pointwise
    /// from one baked at that ImageData's own texels (`bake_at_the_texels_of`), any other at the
    /// resolution the code reads it over (`texture_read_size`), whatever the plan says. `None`
    /// where it is one.
    fn baked_as_a_texture(
        &mut self,
        pin: &InputPin<TypedAtConstruction>,
        read: &ValueFunctionType,
        label: &str,
    ) -> Result<Option<InputPin<TypedAtConstruction>>> {
        if sampled_image_data_wired_into(self.graph, pin)?.is_some() {
            return Ok(None);
        }
        let producer = pin.require_producer()?;
        if let Some(source) = source_image_data_of(self.graph, pin)? {
            let mut bake =
                HirBake::new_stored_in(read.clone(), Some(&self.filter.storage_formats()))?;
            bake.label = Some(label.to_owned());
            let baked = bake_at_the_texels_of(self.graph, bake, producer, source)?;
            let mut reading = InputPin::new_typed("baked", read.pin_type());
            reading.connect(baked)?;
            return Ok(Some(reading));
        }
        let size = texture_read_size(self.graph, pin)?;
        let baked = self.read_baked(producer, read, Some(size), &BakeReach::AtItsPoints, label)?;
        Ok(Some(baked))
    }

    /// The function shader of these calls, whose root is the call `root`, read by code sampling
    /// it, an ImageData, as a texture of its own through a sampler of `root_edge_sampler`.
    fn into_function_shader(
        self,
        root: usize,
        root_edge_sampler: Option<SamplerFilter>,
    ) -> FunctionShader {
        FunctionShader {
            calls: self.calls,
            root,
            leaves: self.leaves,
            filter: self.filter,
            returned_by: self.returned_by,
            root_edge_sampler,
        }
    }

    /// A pin reading `producer`, a function read as `read`, through a `HirStored` of it baked at
    /// `resolution` - where none is given, as the reader's points say - over the frame grown by
    /// `reach`, added to the graph, labelled `label`.
    fn read_baked(
        &mut self,
        producer: OutputPin<TypedAtConstruction>,
        read: &ValueFunctionType,
        resolution: Option<OutputPin<DtyImageSize>>,
        reach: &BakeReach,
        label: &str,
    ) -> Result<InputPin<TypedAtConstruction>> {
        let resolution = match (resolution, self.reader.points) {
            (Some(resolution), _) => Some(resolution),
            (None, ReaderPoints::Particles(_)) => None,
            (None, ReaderPoints::Grid(_) | ReaderPoints::Unknown) => Some(self.graph.render_size()),
        };
        let values = |name: &str, values: &[(String, OutputPin<TypedAtConstruction>)]| {
            (values.iter().find(|(id, _)| id == name))
                .map(|(_, value)| value.clone())
                .with_internal_context(|| format!("a dilation reads `{name}`, never given"))
        };
        // How far it is read from its points, and what gives each value it names.
        let dilation: Option<(&str, ValueOf)>;
        let by_values;
        let stored_dilation = match reach {
            BakeReach::AtItsPoints => {
                dilation = None;
                Dilation::AtItsPoints
            }
            BakeReach::By {
                expression,
                values: given,
            } => {
                by_values = move |name: &str| values(name, given);
                dilation = Some((expression, &by_values));
                Dilation::FromInput(SlotId::new(HirStored::DILATION)?)
            }
            BakeReach::AsItsReaderSays => {
                let ReaderPoints::Particles(rule) = self.reader.points else {
                    return Err(internal_error!(
                        "only a particle rule says how far it reads"
                    ));
                };
                match rule.bounds {
                    None | Some(Bounds::AtThePoint) => {
                        dilation = None;
                        Dilation::AtItsPoints
                    }
                    Some(Bounds::Dilate(expression)) => {
                        dilation = Some((expression, rule.value_of));
                        Dilation::FromInput(SlotId::new(HirStored::DILATION)?)
                    }
                    Some(Bounds::Unbounded) => {
                        dilation = None;
                        Dilation::Unbounded
                    }
                }
            }
            BakeReach::Anywhere => {
                dilation = None;
                Dilation::Unbounded
            }
        };
        let source = match resolution {
            Some(_) => ResolutionSource::FromInput(SlotId::new(HirStored::RESOLUTION)?),
            None => ResolutionSource::HostFootprint,
        };
        let mut storage = StorageRequirement::new(self.filter.storage_formats(), source);
        storage.dilation = stored_dilation;
        let image_type = DataType::Slot(SlotType::Leaf(read.leaf_type()));
        let mut stored = HirStored::new(image_type, AcceptedEncodings::Any, storage)?;
        stored.label = Some(label.to_owned());
        stored.image.connect(producer)?;
        if let Some(resolution) = resolution {
            stored.connect_resolution(resolution)?;
        }
        if let (Some((expression, value_of)), Some(pin)) = (dilation, stored.dilation.as_mut()) {
            // One texel of the bake, in the scene's units.
            let footprint = |graph: &mut IrGraph| -> Result<OutputPin<DtyNumber>> {
                let Some(resolution) = resolution else {
                    return Ok(graph.add_node(HirConstant::new(NumberValue(reference_footprint()))));
                };
                let mut split = HirSplitImageSize::new();
                split.size.connect(resolution);
                let split = graph.add_node(split);
                let mut texel = HirMathExpression::new("2.0 / {height}");
                texel.input_pin("height")?.connect(split.height)?;
                Ok(graph.add_node(texel))
            };
            pin.connect(add_dilation_expression(
                self.graph, expression, value_of, &footprint,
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
            let index = self.call(&input.pin, &input.reads, ImageReading::OfTheScene, None)?;
            let Some(Called::Constant { leaf, .. }) = self.calls.get(index) else {
                return Err(unsupported_error!(
                    "a colour space computed by a function: wire a value into `{space}`"
                ));
            };
            leaves.push((space.clone(), *leaf));
        }
        Ok(NamedSpaces(leaves))
    }

    /// The root of `captured`'s code read as `read`, every call before it added: each of its leaves
    /// a leaf of this shader, fed by what is wired into its capture of that index, an ImageData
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
        // A function that is an ImageData is read past its edge, and its texels filtered, as its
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
                    // The root's, sampled as its ImageData arrives, convert into what its new
                    // reader reads, in the space its leaf `read_space` holds.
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
                LeafKind::ImageData(_) => {
                    let (sampled, reading) = sample_reading(&|leaf, _| leaf == index)
                        .with_internal_context(|| format!("no call samples the image {index}"))?;
                    let accepts = match sampled {
                        Sampled::Known(encoding) => sampled_accepts(self.filter, encoding, reading),
                        Sampled::AtRuntime { .. } => AcceptedEncodings::Any,
                    };
                    (LeafKind::ImageData(accepts), "image")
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
                let item = add_texture_reading_part(
                    composer,
                    code,
                    |_, inputs| {
                        let (wired, root) = part_bound_to(&inputs.function_input)?;
                        let (_, size) = part_bound_to(&inputs.size_input)?;
                        let sampled_region =
                            (shader.source_binding_of(wired, names)).map(|texture| {
                                SampledRegion::of(&texture, names.uniform_variable, shader.filter)
                            });
                        Ok(ReadAdapters {
                            root,
                            size,
                            sampled_region,
                        })
                    },
                    |composer, inputs| {
                        let (wired, _) = part_bound_to(&inputs.function_input)?;
                        let read = &inputs.texture_read;
                        let texture = (shader.sampled_binding_of(wired, names))
                            .with_internal_context(|| {
                                format!(
                                    "the image `{}`, read as a texture, is wired no ImageData",
                                    read.image
                                )
                            })?;
                        CapturedTexture::of(composer, &texture, read.filter)
                    },
                )?;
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
                        GridShape::of_function(&read.form)
                            .internal_context("a sampled function of no grid")?,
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
                        GridShape::of_function(&read.form)
                            .internal_context("a sampled function of no grid")?,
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

/// What an ImageData sampled as `encoding` is bound as, filtered by `filter`, read as `reading`
/// says: weighting its texels by their alpha, the hand filter premultiplies each texel itself, and
/// a hardware sampler filters what it is given. An ImageData read as a texture is bound in the
/// encoding it is read in.
// TODO(Color) a hardware sampler blends an sRGB-encoded ImageData's colours in sRGB, not in linear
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

/// The encoding an ImageData of `image` read in `read` is sampled in: `read` without its alpha
/// where the ImageData holds none, so it is opaque past its texels too, where one transparent
/// outside them fades out - showing over black there - and converted into `read` once sampled.
fn sampled_encoding(read: Encoding, image: &DataType) -> Encoding {
    let holds_no_alpha = (image.as_slot().and_then(SlotType::as_leaf))
        .is_some_and(|leaf| !leaf.wrappers().with_alpha);
    match read {
        Encoding::Color { space, alpha } if holds_no_alpha && alpha.has_alpha() => {
            Encoding::color(space, AlphaEncoding::Opaque)
        }
        Encoding::Radiance { unit, alpha } if holds_no_alpha && alpha.has_alpha() => {
            Encoding::Radiance {
                unit,
                alpha: AlphaEncoding::Opaque,
            }
        }
        read => read,
    }
}

/// Where a shader filtering by `filter` an ImageData it reads as `reading` says, sampled as it
/// arrives, filters the texels it converts by flags: by hand only where it weighs them by their
/// alpha, as a texel premultiplied first; else as stored.
// TODO(Color) a hardware sampler blends the texels of an ImageData sampled as it arrives as they
// are stored, a straight one's transparent colours bleeding into its neighbours: a sampler reading
// such an ImageData as an ImageFunction of the scene would need it premultiplied first, in its own
// space.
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
