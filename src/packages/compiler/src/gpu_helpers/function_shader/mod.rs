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
pub(crate) use sample::reads_images_of;
use sample::{SampledSpan, premultiplied, sample_body_wgsl};
use value_read::read_as;
pub(crate) use value_read::{WHITE_AT_ALPHA_ENCODING, encoding_read_as, white_at_alpha_wgsl};

use super::hir_constant_sampler::NO_ANISOTROPY;
use super::{TextureReads, UniformFields};
use crate::FRAME_WGSL;
use crate::hir_graph::{HirNode, TypedHirNode};
use crate::ir::{
    HirConstant, HirImageSpan, HirSampler, HirValueFunction, ImageSpanOutputs, IrGraph, IrNode,
    RowLayout, ValueFunctionTable, ValueFunctionType, output_spec,
};
use crate::pin::{
    InputPin, InputPinGroup, IntoOutputPin, OutputPin, OutputPinAddress, OutputPinSpec, PinType,
    TypedAtConstruction,
};
use crate::table::HirPackTable;
use crate::uniform_field::wgsl_type_of;
use crate::wgsl_composer::{
    CodeEnvironment, ComposedShader, PartFunction, PartItem, WgslComposer, WrittenNames,
};
use glam::DVec2;
use runtime::gpu::texel_conversion::{encoding_conversion_wgsl, value_conversion_wgsl};
use runtime::operations::prelude::{
    DataType, DtySampler, DtySamplerAddressMode, MipmapMode, SamplerFilter,
};
use slots::pixels_per_scene_unit;
use slots::{AcceptedEncodings, Application, Encoding, GridShape, ValueType};
use std::collections::HashMap;
use std::fmt;
use std::sync::LazyLock;
use utils::{Error, OptionExt, Result, unsupported_error, user_error};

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

/// The WGSL declaring the footprint: the size, in the scene frame (`slots`'s `frame.rs`), of the
/// area one evaluation stands for, always greater than 0, which any ValueFunction reads through
/// `footprint()`, its widest side - to antialias an edge, pick a level of detail, size a filter -
/// or `footprint_per_axis()`, its extent along each axis. It starts as one pixel of the reference
/// frame ([`REFERENCE_FRAME_HEIGHT_IN_PIXELS`]), which an entry point replaces before it calls a
/// ValueFunction ([`set_footprint_wgsl`]). See `321-Function Inputs in Particle Kernels.md`.
pub(crate) fn footprint_wgsl() -> &'static str {
    static WGSL: LazyLock<String> = LazyLock::new(|| {
        let reference_frame = DVec2::splat(REFERENCE_FRAME_HEIGHT_IN_PIXELS.into());
        let pixel = 1. / pixels_per_scene_unit(reference_frame);
        format!(
            "var<private> {FOOTPRINT_VARIABLE}: vec2f = vec2f({pixel:?});\nfn footprint() -> f32 {{ return max({FOOTPRINT_VARIABLE}.x, {FOOTPRINT_VARIABLE}.y); }}\nfn footprint_per_axis() -> vec2f {{ return {FOOTPRINT_VARIABLE}; }}\n"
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

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum LeafKind {
    /// A single value called as a constant function: a field of the caller's uniform block,
    /// taking a value of `takes`, the ValueType its producer gives, and storing it in `encoding`,
    /// which the compiler converts it into (`UboField::taken_value_type`: an Enum's option as its
    /// number).
    Value {
        takes: ValueType,
        encoding: Encoding,
    },
    /// An image sampled as a function (`Called::Sample`): a `texture_2d<f32>` accepting this, and
    /// where the hardware filters it a `sampler` ([`LeafBindingKind::Sampler`]).
    Image(AcceptedEncodings),
    /// A Table's rows packed into one buffer of 32-bit words as this lays them out (`HirPackTable`),
    /// read through accessors: a read-only storage `array<u32>`. Its producer is the Table, packed
    /// by the pass binding it, so only a Table ever crosses a call.
    Rows(RowLayout),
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
    /// A `texture_2d<f32>` accepting this, fed by the leaf's producer.
    Texture(&'a AcceptedEncodings),
    /// The sampler of an image the hardware filters, which no producer feeds: bound to a
    /// [`HirLinearSampler`] the shader's pass adds itself, reading the image's span for its address
    /// modes, so it never crosses a call.
    Sampler,
    /// A field of the uniform block of how an image spans the frame, read from the image the
    /// leaf's producer gives (`HirImageSpan`) where the shader's pass binds it, so it never
    /// crosses a call.
    Span(SpanPart),
    /// A read-only storage `array<u32>` of a Table's rows packed as this lays them out, fed by the
    /// leaf's producer, a Table, packed (`HirPackTable`).
    Rows(&'a RowLayout),
}

/// A part of how an image read as a function spans the frame (`HirImageSpan`), each a field of
/// the uniform block of the shader reading it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SpanPart {
    /// The corners of the region it spans, `vec2f`s.
    Min,
    Max,
    /// What it is outside it, an `i32` (`slots::Outside::shader_index`).
    Outside,
}

impl SpanPart {
    const ALL: [SpanPart; 3] = [SpanPart::Min, SpanPart::Max, SpanPart::Outside];

    /// The name of its field for the image leaf `texture`.
    pub(crate) fn field_name(self, texture: &str) -> String {
        match self {
            SpanPart::Min => format!("{texture}_min"),
            SpanPart::Max => format!("{texture}_max"),
            SpanPart::Outside => format!("{texture}_outside"),
        }
    }

    pub(crate) fn wgsl_type(self) -> &'static str {
        match self {
            SpanPart::Min | SpanPart::Max => "vec2f",
            SpanPart::Outside => "i32",
        }
    }

    /// Its output of `span`.
    pub(crate) fn of(self, span: &ImageSpanOutputs) -> OutputPin<TypedAtConstruction> {
        match self {
            SpanPart::Min => span.min.into_output_pin(),
            SpanPart::Max => span.max.into_output_pin(),
            SpanPart::Outside => span.outside.into_output_pin(),
        }
    }
}

/// The name of the sampler an image leaf `texture`, filtered by the hardware, is sampled with.
pub(crate) fn sampler_name(texture: &str) -> String {
    format!("{texture}_sampler")
}

/// The sampler an image leaf filtered by the hardware is bound with: linear, wrapped as its
/// image's span says (`address_mode`, `HirImageSpan`), as the hand filter is.
#[derive(Debug, Clone, HirNode)]
pub(crate) struct HirLinearSampler {
    pub label: Option<String>,
    pub address_mode: InputPin<DtySamplerAddressMode>,
}

impl HirLinearSampler {
    /// Wrapping as `span`, its image's, says.
    pub(crate) fn of(span: &ImageSpanOutputs) -> Self {
        let mut sampler = Self::default();
        sampler.address_mode.connect(span.address_mode);
        sampler
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("sampler", DataType::SAMPLER)]
    }
}

impl TypedHirNode for HirLinearSampler {
    type Outputs = Result<OutputPin<DtySampler>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let mut sampler = HirSampler::new();
        sampler.label = self.label;
        let filter = graph.add_node(HirConstant::new(SamplerFilter::Linear));
        sampler.magnification.connect(filter);
        sampler.minification.connect(filter);
        sampler
            .mipmap_mode
            .connect(graph.add_node(HirConstant::new(MipmapMode::Nearest)));
        sampler.set_address_mode(self.address_mode.require_producer()?);
        sampler.anisotropy = NO_ANISOTROPY;
        Ok(graph.add_node(sampler))
    }
}

/// How the parts of a [`FunctionShader`] read its leaves from its caller's prelude: a value as
/// `<uniform_variable>.<binding>`, an image's texture (and sampler) as `<binding>`
/// ([`Self::binding`]).
pub(crate) struct LeafNames {
    pub(crate) uniform_variable: &'static str,
    pub(crate) prefix: String,
}

impl LeafNames {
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
        /// Each Table input, and the index of the leaf of its rows.
        tables: Vec<(ValueFunctionTable, usize)>,
    },
    /// The single value of the leaf at this index, called as a constant function of what its
    /// caller passes.
    Constant {
        leaf: usize,
        read: ValueFunctionType,
    },
    /// The image of the leaf at this index, sampled at the 2D position its caller passes,
    /// filtered as the shader's consumer chooses (`sample.rs`).
    Sample {
        leaf: usize,
        read: ValueFunctionType,
    },
}

impl FunctionShader {
    /// What is wired into `pin`, called as `read`: a ValueFunction, converted to its ValueType
    /// and its encoding where it computes others (`encoding_read_as`: a shape drawn), a single
    /// value, called as a constant function of it, or an image, sampled as a function of a 2D
    /// position (`sample.rs`) - filtered as `filter` says, its
    /// consumer's choice. Each Table a ValueFunction reads is a leaf, once per Table and layout,
    /// packed where it is bound ([`LeafKind::Rows`]).
    pub(crate) fn of(
        graph: &IrGraph,
        pin: &InputPin<TypedAtConstruction>,
        read: &ValueFunctionType,
        filter: ImageFilter,
    ) -> Result<Self> {
        let mut calls = Calls {
            graph,
            filter,
            calls: Vec::new(),
            resolved: HashMap::new(),
            leaves: Vec::new(),
        };
        let root = calls.call(pin, read)?;
        let Calls { calls, leaves, .. } = calls;
        Ok(Self {
            calls,
            root,
            leaves,
            filter,
        })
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

    /// What a shader composing it declares for its leaves, named as `names` says: a field for a
    /// value, a texture for an image, and its sampler where the hardware filters it.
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
                LeafKind::Rows(layout) => bindings.push(LeafBinding {
                    name,
                    leaf,
                    kind: LeafBindingKind::Rows(layout),
                }),
                LeafKind::Image(accepts) => {
                    if self.filter == ImageFilter::Hardware {
                        bindings.push(LeafBinding {
                            name: sampler_name(&name),
                            leaf,
                            kind: LeafBindingKind::Sampler,
                        });
                    }
                    bindings.extend(SpanPart::ALL.map(|part| LeafBinding {
                        name: part.field_name(&name),
                        leaf,
                        kind: LeafBindingKind::Span(part),
                    }));
                    bindings.push(LeafBinding {
                        name,
                        leaf,
                        kind: LeafBindingKind::Texture(accepts),
                    });
                }
            }
        }
        bindings
    }

    /// [`Self::bindings`] in a shader of its own ([`Self::compose`]).
    pub(crate) fn own_bindings(&self) -> Vec<LeafBinding<'_>> {
        self.bindings(&Self::own_names())
    }

    /// The textures among its own bindings, as `shader` names them, and what each accepts: what
    /// the pass running `shader` samples.
    pub(crate) fn texture_reads(&self, shader: &ComposedShader) -> Result<TextureReads> {
        let mut reads = Vec::new();
        for LeafBinding { name, kind, .. } in self.own_bindings() {
            match kind {
                LeafBindingKind::Texture(accepts) => {
                    reads.push((shader.binding(&name)?.to_owned(), accepts.clone()));
                }
                LeafBindingKind::Field { .. }
                | LeafBindingKind::Sampler
                | LeafBindingKind::Span(_)
                | LeafBindingKind::Rows(_) => {}
            }
        }
        Ok(TextureReads::ByName(reads))
    }

    /// Plugs `pass`'s pins of its own bindings, each named after the field or binding as the
    /// shaders write it: a field as `field_names` names it in the uniform block, declared and fed
    /// by its leaf, or by its image's span (`HirImageSpan`); a texture as `binding_names` names
    /// it, fed by its leaf, and rows too, fed by its Table packed in `graph`; a sampler fed by a
    /// [`HirLinearSampler`] added to `graph`.
    pub(crate) fn plug_bindings(
        &self,
        pass: &mut (impl UniformFields + InputPinGroup),
        graph: &mut IrGraph,
        field_names: &ComposedShader,
        binding_names: &ComposedShader,
    ) -> Result<()> {
        let mut spans: HashMap<LeafName, ImageSpanOutputs> = HashMap::new();
        let mut span_of = |graph: &mut IrGraph, leaf: &FunctionLeaf| -> Result<ImageSpanOutputs> {
            if let Some(span) = spans.get(&leaf.name) {
                return Ok(*span);
            }
            let mut span = HirImageSpan::new();
            span.image.connect(leaf.producer.clone())?;
            let span = graph.add_node(span);
            spans.insert(leaf.name.clone(), span);
            Ok(span)
        };
        for LeafBinding { name, leaf, kind } in self.own_bindings() {
            match kind {
                LeafBindingKind::Field { takes, encoding } => {
                    let field = field_names.member(UNIFORM_STRUCT, &name)?;
                    pass.declare_uniform_field_taking(field, takes, *encoding, None)?;
                    pass.input_pin(field)?.connect(leaf.producer.clone())?;
                }
                LeafBindingKind::Texture(_) => {
                    (pass.input_pin(binding_names.binding(&name)?)?)
                        .connect(leaf.producer.clone())?;
                }
                LeafBindingKind::Rows(layout) => {
                    let binding = binding_names.binding(&name)?;
                    pass.declare_packed_rows(binding)?;
                    let packed = {
                        let mut rows = HirPackTable::new(layout.clone());
                        rows.table.connect(leaf.producer.clone())?;
                        graph.add_node(rows)?
                    };
                    pass.input_pin(binding)?.connect(packed)?;
                }
                LeafBindingKind::Sampler => {
                    let sampler = HirLinearSampler::of(&span_of(graph, leaf)?);
                    (pass.input_pin(binding_names.binding(&name)?)?)
                        .connect(graph.add_node(sampler)?)?;
                }
                LeafBindingKind::Span(part) => {
                    let field = field_names.member(UNIFORM_STRUCT, &name)?;
                    (pass.input_pin(field)?).connect(part.of(&span_of(graph, leaf)?))?;
                }
            }
        }
        Ok(())
    }

    /// How a shader of its own ([`Self::compose`]) reads its leaves.
    fn own_names() -> LeafNames {
        LeafNames {
            uniform_variable: UNIFORM_VARIABLE,
            prefix: String::new(),
        }
    }

    /// The shader of its own: each function a part of it, the uniform block holding
    /// `consumer_fields` (each a name and a WGSL type) and the single values, its images bound
    /// after it, and the entry point `entry` writes, given the written name of the root
    /// function - which sets the footprint ([`FOOTPRINT_VARIABLE`]). Its leaves are bound as
    /// [`Self::own_bindings`] says.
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
        let root = self.add_to(&mut composer, &Self::own_names())?;
        composer.finish(|written| entry(written, written.function(root)?))
    }

    /// The prelude of a shader of its own: its uniform block, its textures and samplers, then
    /// `consumer_bindings`, the footprint and the conversions.
    fn prelude_wgsl(
        &self,
        consumer_fields: &[(&str, &str)],
        consumer_bindings: &[String],
    ) -> Result<String> {
        let mut members = (consumer_fields.iter())
            .map(|(name, ty)| format!("{name}: {ty}"))
            .collect::<Vec<_>>();
        let mut bindings = Vec::new();
        for LeafBinding { name, kind, .. } in self.own_bindings() {
            match kind {
                LeafBindingKind::Field { encoding, .. } => {
                    members.push(format!("{name}: {}", wgsl_type_of(encoding)?));
                }
                LeafBindingKind::Texture(_) => {
                    bindings.push(format!("var {name}: texture_2d<f32>;"));
                }
                LeafBindingKind::Sampler => bindings.push(format!("var {name}: sampler;")),
                LeafBindingKind::Span(part) => {
                    members.push(format!("{name}: {}", part.wgsl_type()))
                }
                LeafBindingKind::Rows(_) => {
                    bindings.push(format!("var<storage, read> {name}: array<u32>;"));
                }
            }
        }
        let mut prelude = String::new();
        let mut binding = 0;
        if !members.is_empty() {
            prelude += &format!(
                "struct {UNIFORM_STRUCT} {{ {} }}\n@group(0) @binding(0) var<uniform> {UNIFORM_VARIABLE}: {UNIFORM_STRUCT};\n",
                members.join(", ")
            );
            binding += 1;
        }
        for declaration in bindings.iter().chain(consumer_bindings) {
            prelude += &format!("@group(0) @binding({binding}) {declaration}\n");
            binding += 1;
        }
        Ok(prelude + footprint_wgsl() + conversions_wgsl() + FRAME_WGSL)
    }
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
enum Wired<'a> {
    Code(&'a HirValueFunction),
    /// A single value, typed as it produces, not as the pin reads it.
    Value(OutputPin<TypedAtConstruction>),
    /// An image, sampled as a function of a 2D position.
    Sample(OutputPin<TypedAtConstruction>),
}

fn wired_into<'a>(graph: &'a IrGraph, pin: &InputPin<TypedAtConstruction>) -> Result<Wired<'a>> {
    let address = pin.require_producer()?.address;
    let node = (graph.nodes.get(address.node.0))
        .with_internal_context(|| format!("the pin `{}` reads no IrNode", pin.name))?;
    if let IrNode::ValueFunction(function) = node {
        return Ok(Wired::Code(function));
    }
    let pin_type = output_spec(&graph.nodes, address)?.pin_type;
    let is_image = pin_type.as_data().is_some_and(DataType::is_image);
    match pin_type {
        PinType::ValueFunction(_) => Err(unsupported_error!(
            "calling the {pin_type} wired into `{}`, which no ValueFunction computes",
            pin.name
        )),
        PinType::Data(_) if is_image => Ok(Wired::Sample(OutputPin::new_typed(address, pin_type))),
        PinType::Data(_) => Ok(Wired::Value(OutputPin::new_typed(address, pin_type))),
    }
}

/// The ValueFunctions, single values and images called, resolved as the wiring is walked.
struct Calls<'a> {
    graph: &'a IrGraph,
    /// How each image sampled is filtered.
    filter: ImageFilter,
    calls: Vec<Called>,
    /// The index in `calls` of each producer, by the type it is read as: a ValueFunction read
    /// along several paths (a diamond) is resolved once.
    resolved: HashMap<(OutputPinAddress, ValueFunctionType), usize>,
    leaves: Vec<FunctionLeaf>,
}

impl Calls<'_> {
    /// What is wired into `pin`, read as `read`: its index in `calls`, those it calls before it.
    fn call(
        &mut self,
        pin: &InputPin<TypedAtConstruction>,
        read: &ValueFunctionType,
    ) -> Result<usize> {
        let key = (pin.require_producer()?.address, read.clone());
        if let Some(&index) = self.resolved.get(&key) {
            return Ok(index);
        }
        let called = match wired_into(self.graph, pin)? {
            Wired::Code(function) => {
                let bound_functions = (function.inputs.iter())
                    .map(|input| {
                        // A function lifted or called by the domain rule is called as it
                        // computes.
                        let read = match input.application {
                            Application::Direct => input.reads.clone(),
                            Application::Lifted | Application::ByDomainRule => {
                                input.wired_type()?
                            }
                        };
                        Ok((input.id.to_string(), self.call(&input.pin, &read)?))
                    })
                    .collect::<Result<_>>()?;
                let tables = (function.tables.iter())
                    .map(|table| {
                        let producer = table.pin.require_producer()?;
                        let rows = LeafKind::Rows(table.layout.clone());
                        Ok((table.clone(), self.leaf(producer, rows, "rows")))
                    })
                    .collect::<Result<_>>()?;
                Called::Code {
                    function: Box::new(function.clone()),
                    bound_functions,
                    read: read.clone(),
                    tables,
                }
            }
            Wired::Value(producer) => {
                let takes = (producer.pin_type().slot_type())
                    .and_then(|slot_type| slot_type.as_leaf().map(|leaf| *leaf.value_type()))
                    .with_internal_context(|| {
                        format!("the value wired into `{}` is of no ValueType", pin.name)
                    })?;
                let encoding = read.encoding;
                Called::Constant {
                    leaf: self.leaf(producer, LeafKind::Value { takes, encoding }, "value"),
                    read: read.clone(),
                }
            }
            Wired::Sample(image) => {
                if GridShape::of_function(&read.form)? != GridShape::Texture2D {
                    return Err(unsupported_error!(
                        "reading the image wired into `{}` as a {}, a function of another parameter than a 2D position",
                        pin.name,
                        PinType::ValueFunction(read.clone())
                    ));
                }
                // The hand filter premultiplies each texel itself; a hardware sampler filters
                // what it is given.
                // TODO(Color) a hardware sampler blends an sRGB-encoded image's colours in sRGB,
                // not in linear light: to settle with the conversions in files (the plan's step 8).
                let accepts = match self.filter {
                    ImageFilter::Hardware => AcceptedEncodings::only(premultiplied(read.encoding)),
                    ImageFilter::ByHand => AcceptedEncodings::only(read.encoding),
                };
                Called::Sample {
                    leaf: self.leaf(image, LeafKind::Image(accepts), "image"),
                    read: read.clone(),
                }
            }
        };
        self.calls.push(called);
        let index = self.calls.len() - 1;
        self.resolved.insert(key, index);
        Ok(index)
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
    match called {
        Called::Code {
            function,
            bound_functions,
            read,
            tables,
        } => {
            let bound = (bound_functions.iter())
                .map(|(id, index)| Ok((id.as_str(), part_of(parts, *index)?)))
                .collect::<Result<Vec<_>>>()?;
            let mut accessors = function.add_option_constants(composer)?;
            for (table, leaf) in tables {
                let leaf = (shader.leaves.get(*leaf))
                    .with_internal_context(|| format!("no leaf {leaf}"))?;
                accessors.extend(table.add_accessors(composer, &names.binding(&leaf.name), "")?);
            }
            let accessors: Vec<(&str, PartItem)> = (accessors.iter())
                .map(|(name, item)| (name.as_str(), *item))
                .collect();
            let main = add_placed_function(composer, function, &bound, &accessors)?;
            read_as(composer, function, main, read)
        }
        Called::Constant { leaf, read } => {
            let leaf =
                (shader.leaves.get(*leaf)).with_internal_context(|| format!("no leaf {leaf}"))?;
            let body = format!(
                "return {}.{};",
                names.uniform_variable,
                names.binding(&leaf.name)
            );
            add_leaf_function(composer, read, "constant", &body)
        }
        Called::Sample { leaf, read } => {
            let leaf =
                (shader.leaves.get(*leaf)).with_internal_context(|| format!("no leaf {leaf}"))?;
            let texture = names.binding(&leaf.name);
            let span = |part: SpanPart| {
                format!("{}.{}", names.uniform_variable, part.field_name(&texture))
            };
            let body = sample_body_wgsl(
                &texture,
                SampledSpan {
                    min: span(SpanPart::Min),
                    max: span(SpanPart::Max),
                    outside: span(SpanPart::Outside),
                },
                shader.filter,
                &read.encoding,
            )?;
            add_leaf_function(composer, read, "sample", &body)
        }
    }
}

/// A function `name` of `read`, of body `body`, added to `composer` as a part of its own.
fn add_leaf_function(
    composer: &mut WgslComposer,
    read: &ValueFunctionType,
    name: &str,
    body: &str,
) -> Result<PartFunction> {
    let function = read.wgsl_function(name, body)?;
    let part = composer.add_part(&function, &[], &CodeEnvironment::none())?;
    part.function(name)
}

fn part_of(parts: &[PartFunction], index: usize) -> Result<PartFunction> {
    (parts.get(index).copied())
        .with_internal_context(|| format!("the function {index} calls one added after it"))
}
