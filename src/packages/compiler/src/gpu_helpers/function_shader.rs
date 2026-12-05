//! A ValueFunction and every one it calls, composed into the parts of a shader its caller
//! composes: the single values it reads are uniform fields, and the images it reads textures,
//! which the caller declares in its prelude where it binds the rest of its shader's resources
//! (`FunctionLeaf`).

use crate::image::uv_of_position_wgsl;
use crate::ir::{
    HirValueFunction, IrGraph, IrNode, ValueFunctionInput, ValueFunctionType, argument_name,
    output_spec, parameter_wgsl_type,
};
use crate::pin::{InputPin, OutputPin, OutputPinAddress, PinType, TypedAtConstruction};
use crate::shader_interface::{FragmentStageUse, fragment_stage_uses};
use crate::uniform_field::wgsl_type_of;
use crate::wgsl_composer::{
    CodeEnvironment, ComposedShader, PartFunction, PartNames, WgslComposer, WrittenNames,
};
use runtime::gpu::bilinear_filter::bilinear_filter_wgsl;
use runtime::gpu::encoding_conversion::EncodingConversion;
use runtime::gpu::texel_conversion::{encoding_conversion_wgsl, value_conversion_wgsl};
use slots::{Accepts, AlphaEncoding, Application, Encoding, Form, ValueType, ValueTypeStep};
use std::collections::HashMap;
use utils::{Error, OptionExt, Result, unsupported_error, user_error};

/// The struct of the uniform block a shader [`FunctionShader::compose`] composes reads its single
/// values from.
pub(crate) const UNIFORM_STRUCT: &str = "Inputs";
/// The name of the uniform block's variable.
pub(crate) const UNIFORM_VARIABLE: &str = "inputs";
/// The private variable holding the footprint, which each entry point sets before it calls a
/// ValueFunction ([`footprint_wgsl`]).
pub(crate) const FOOTPRINT_VARIABLE: &str = "footprint_of_the_entry";

/// The WGSL declaring the footprint: the size, in scene units, of the area one evaluation stands
/// for, always greater than 0, which any ValueFunction reads through `footprint()` - to antialias
/// an edge, pick a level of detail, size a filter. Each fragment entry point sets it
/// ([`FOOTPRINT_VARIABLE`]) from `fwidth` of the point it evaluates, where control flow is
/// uniform ([`fragment_footprint_wgsl`]). Every fragment shader composing a ValueFunction declares
/// it in its prelude; a particle kernel declares a constant `footprint()` of its own instead
/// (`particles::generated::PARTICLE_FOOTPRINT`).
pub(crate) fn footprint_wgsl() -> String {
    format!(
        "var<private> {FOOTPRINT_VARIABLE}: f32;\nfn footprint() -> f32 {{ return {FOOTPRINT_VARIABLE}; }}\n"
    )
}

/// The statement a fragment entry point sets the footprint with, `point` the 2D point it
/// evaluates, before anything reads it.
pub(crate) fn fragment_footprint_wgsl(written: &WrittenNames, point: &str) -> Result<String> {
    Ok(format!(
        "{} = max(fwidth({point}).x, fwidth({point}).y);",
        written.prelude_item(FOOTPRINT_VARIABLE)?
    ))
}

/// What converting a value between encodings, or on a function's wire, calls, which the prelude
/// of a shader composing a [`FunctionShader`] declares beside [`footprint_wgsl`]; compacted away
/// when nothing calls it.
pub(crate) fn conversions_wgsl() -> String {
    encoding_conversion_wgsl() + value_conversion_wgsl()
}

/// How a function reading an image (`FunctionLeaf::Image`) filters it between its texels.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ImageFilter {
    /// A hardware sampler: one fetch, but its bilinear fraction is quantized with vendor-specific
    /// precision, so its values differ slightly from one GPU to the next.
    Hardware,
    /// Four `textureLoad`s mixed in the shader (`runtime::gpu::bilinear_filter`): the same values
    /// on every GPU (`284-Image Inputs and Image Pixels.md`).
    ByHand,
}

impl ImageFilter {
    /// What a consumer reads an image with unless told otherwise: by hand, deterministic, for
    /// little cost - 4 million particles reading an image 4 times per step took 3.49 ms of GPU per
    /// frame by hand against 3.30 ms with a hardware sampler, sprites included (RTX 2060, the
    /// `_extras_image_read_at_scale` bench).
    pub const DEFAULT: ImageFilter = ImageFilter::ByHand;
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
}

/// What a [`FunctionShader`] reads from its caller's resources, each named apart from the others
/// (`value_<index>`, `image_<index>`): its caller declares it in its prelude, prefixed as
/// [`LeafNames`] says, and connects its producer to the pin binding it.
#[derive(Clone, Debug)]
pub(crate) struct FunctionLeaf {
    pub(crate) name: String,
    pub(crate) producer: OutputPin<TypedAtConstruction>,
    pub(crate) kind: LeafKind,
}

#[derive(Clone, Debug)]
pub(crate) enum LeafKind {
    /// A single value called as a constant function: a field of the caller's uniform block, in
    /// this encoding.
    Value(Encoding),
    /// An image read as a function of a position: a `texture_2d<f32>` accepting this, and for a
    /// hardware filter a `sampler` named after it ([`sampler_name`]).
    Image {
        accepts: Accepts,
        filter: ImageFilter,
    },
}

/// The name of the sampler an image leaf `texture`, filtered by the hardware, is sampled with.
pub(crate) fn sampler_name(texture: &str) -> String {
    format!("{texture}_sampler")
}

/// The sampler an image leaf filtered by the hardware is bound with: linear, clamped to its
/// edges, as the hand filter is.
pub(crate) fn linear_sampler() -> super::HirConstantSampler {
    use runtime::operations::prelude::{MipmapMode, SamplerAddressModes, SamplerFilter};
    super::HirConstantSampler::new(
        SamplerFilter::Linear,
        MipmapMode::Nearest,
        super::hir_constant_sampler::NO_ANISOTROPY,
        SamplerAddressModes::default(),
    )
}

/// How the parts of a [`FunctionShader`] read its leaves from its caller's prelude: a value as
/// `<uniform_variable>.<prefix><name>`, an image's texture (and sampler) as `<prefix><name>`.
pub(crate) struct LeafNames<'a> {
    pub(crate) uniform_variable: &'a str,
    pub(crate) prefix: &'a str,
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
    },
    /// A single value called as a constant function of what its caller passes: the leaf at
    /// this index.
    Constant {
        leaf: usize,
        read: ValueFunctionType,
    },
    /// An image read at the position its caller passes, the leaf at this index.
    Sampled {
        leaf: usize,
        read: ValueFunctionType,
    },
}

impl FunctionShader {
    /// What is wired into `pin`, called as `read`: a ValueFunction, converted to its ValueType
    /// and its encoding where it computes others (`encoding_read_as`: a shape drawn), a single
    /// value, called as a constant function of it, or an image, read at a position through a
    /// function filtering it as `filter` says.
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
        Ok(Self {
            calls: calls.calls,
            root,
            leaves: calls.leaves,
        })
    }

    pub(crate) fn leaves(&self) -> &[FunctionLeaf] {
        &self.leaves
    }

    /// Its root's function, its parts added to `composer`, whose prelude declares its leaves as
    /// `names` says, [`footprint_wgsl`] and [`conversions_wgsl`].
    pub(crate) fn add_to(
        &self,
        composer: &mut WgslComposer,
        names: &LeafNames,
    ) -> Result<PartFunction> {
        // Each one's callees come before it, so their parts are already added.
        let mut parts = Vec::with_capacity(self.calls.len());
        for called in &self.calls {
            parts.push(add_part(composer, called, &parts, &self.leaves, names)?);
        }
        part_of(&parts, self.root)
    }

    /// Why it needs the fragment stage - a derivative, a sample choosing its own level - in its
    /// own code or a function it calls; empty when it runs in any stage. A compute consumer bakes
    /// a function needing it, which it can never compose.
    pub(crate) fn fragment_stage_uses(&self) -> Result<Vec<FragmentStageUse>> {
        let mut composer = WgslComposer::new(&self.prelude_wgsl(&[]))?;
        let root = self.add_to(&mut composer, &Self::OWN_NAMES)?;
        Ok(fragment_stage_uses(composer.module(), root.handle()))
    }

    /// How a shader of its own ([`Self::compose`]) reads its leaves.
    const OWN_NAMES: LeafNames<'static> = LeafNames {
        uniform_variable: UNIFORM_VARIABLE,
        prefix: "",
    };

    /// The shader of its own: each function a part of it, the uniform block holding
    /// `consumer_fields` (each a name and a WGSL type) and the single values, its images bound
    /// after it, and the entry point `entry` writes, given the written name of the root
    /// function - which sets the footprint ([`FOOTPRINT_VARIABLE`]). Returns it with its leaves,
    /// each by its prelude name.
    pub(crate) fn compose(
        self,
        consumer_fields: &[(&str, &str)],
        entry: impl FnOnce(&WrittenNames, &str) -> Result<String>,
    ) -> Result<(ComposedShader, Vec<FunctionLeaf>)> {
        let mut composer = WgslComposer::new(&self.prelude_wgsl(consumer_fields))?;
        let root = self.add_to(&mut composer, &Self::OWN_NAMES)?;
        let composed = composer.finish(|written| entry(written, written.function(root)?))?;
        Ok((composed, self.leaves))
    }

    /// The prelude of a shader of its own: its uniform block, its textures and samplers, the
    /// footprint and the conversions.
    fn prelude_wgsl(&self, consumer_fields: &[(&str, &str)]) -> String {
        let mut members = (consumer_fields.iter())
            .map(|(name, ty)| format!("{name}: {ty}"))
            .collect::<Vec<_>>();
        let mut bindings = Vec::new();
        for leaf in &self.leaves {
            match &leaf.kind {
                LeafKind::Value(encoding) => {
                    // Of a type `of` already wrote a function returning.
                    let ty = wgsl_type_of(encoding).unwrap_or("f32");
                    members.push(format!("{}: {ty}", leaf.name));
                }
                LeafKind::Image { filter, .. } => {
                    bindings.push(format!("var {}: texture_2d<f32>;", leaf.name));
                    if *filter == ImageFilter::Hardware {
                        bindings.push(format!("var {}: sampler;", sampler_name(&leaf.name)));
                    }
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
        for declaration in bindings {
            prelude += &format!("@group(0) @binding({binding}) {declaration}\n");
            binding += 1;
        }
        prelude + &footprint_wgsl() + &conversions_wgsl()
    }
}

/// The error a consumer that cannot bake a function gives for `uses`, why it needs the fragment
/// stage, each located.
pub(crate) fn needs_the_fragment_stage_error(uses: &[FragmentStageUse], consumer: &str) -> Error {
    let reasons = (uses.iter())
        .map(|found| {
            format!(
                "`{}` in `{}`",
                found.what,
                written_function_name(&found.function)
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    user_error!("{consumer} reads a function needing the fragment stage, through {reasons}").fix(
        "compute it without derivatives nor `textureSample` (`textureSampleLevel` runs anywhere), or read it as a function of a 2D position, which is baked",
    )
}

/// `name` without the prefix the composer names a part's items with apart (`p3_`).
fn written_function_name(name: &str) -> &str {
    let unprefixed = name.strip_prefix('p').and_then(|rest| {
        let digits = rest.find(|character: char| !character.is_ascii_digit())?;
        (digits > 0)
            .then(|| rest[digits..].strip_prefix('_'))
            .flatten()
    });
    unprefixed.unwrap_or(name)
}

/// What a pin is wired to, as a ValueFunction calls it.
enum Wired<'a> {
    Code(&'a HirValueFunction),
    /// A single value, typed as it produces, not as the pin reads it.
    Value(OutputPin<TypedAtConstruction>),
    /// An image, read as the function of a position.
    Image(OutputPin<TypedAtConstruction>),
}

fn wired_into<'a>(graph: &'a IrGraph, pin: &InputPin<TypedAtConstruction>) -> Result<Wired<'a>> {
    let address = pin.require_producer()?.address;
    let node = (graph.nodes.get(address.node.0))
        .with_internal_context(|| format!("the pin `{}` reads no IrNode", pin.name))?;
    if let IrNode::ValueFunction(function) = node {
        return Ok(Wired::Code(function));
    }
    let pin_type = output_spec(&graph.nodes, address)?.pin_type;
    let is_image = (pin_type.as_data_slot())
        .and_then(slots::SlotType::as_leaf)
        .is_some_and(slots::LeafType::is_image);
    let is_any_image = pin_type.as_data().is_some_and(|data| data.is_image());
    match pin_type {
        PinType::ValueFunction(_) => Err(unsupported_error!(
            "calling the {pin_type} wired into `{}`, which no ValueFunction computes",
            pin.name
        )),
        PinType::Data(_) if is_image || is_any_image => {
            Ok(Wired::Image(OutputPin::new_typed(address, pin_type)))
        }
        PinType::Data(_) => Ok(Wired::Value(OutputPin::new_typed(address, pin_type))),
    }
}

/// The ValueFunctions, single values and images called, resolved as the wiring is walked.
struct Calls<'a> {
    graph: &'a IrGraph,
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
                Called::Code {
                    function: Box::new(function.clone()),
                    bound_functions,
                    read: read.clone(),
                }
            }
            Wired::Value(producer) => Called::Constant {
                leaf: self.leaf(producer, LeafKind::Value(read.encoding), "value"),
                read: read.clone(),
            },
            Wired::Image(producer) => {
                if !read.leaf_type().is_image() {
                    return Err(unsupported_error!(
                        "reading the image wired into `{}` as a {}, a function of no single 2D position",
                        pin.name,
                        PinType::ValueFunction(read.clone())
                    ));
                }
                let kind = LeafKind::Image {
                    accepts: Accepts::only(premultiplied(read.encoding)),
                    filter: self.filter,
                };
                Called::Sampled {
                    leaf: self.leaf(producer, kind, "image"),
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
        name: &str,
    ) -> usize {
        let existing = (self.leaves.iter()).position(|leaf| {
            leaf.producer.address == producer.address
                && match (&leaf.kind, &kind) {
                    (LeafKind::Value(one), LeafKind::Value(other)) => one == other,
                    (
                        LeafKind::Image { accepts, filter },
                        LeafKind::Image {
                            accepts: other_accepts,
                            filter: other_filter,
                        },
                    ) => accepts == other_accepts && filter == other_filter,
                    (LeafKind::Value(_), LeafKind::Image { .. })
                    | (LeafKind::Image { .. }, LeafKind::Value(_)) => false,
                }
        });
        if let Some(index) = existing {
            return index;
        }
        let index = self.leaves.len();
        self.leaves.push(FunctionLeaf {
            name: format!("{name}_{index}"),
            producer,
            kind,
        });
        index
    }
}

/// `encoding`, its alpha premultiplied where it is straight: what an image is filtered in, so a
/// transparent texel's colour, which it does not show, bleeds into no neighbour.
fn premultiplied(encoding: Encoding) -> Encoding {
    match encoding {
        Encoding::Color {
            storage,
            space,
            alpha: AlphaEncoding::Straight,
        } => Encoding::Color {
            storage,
            space,
            alpha: AlphaEncoding::Premultiplied,
        },
        Encoding::Radiance {
            width,
            unit,
            alpha: AlphaEncoding::Straight,
        } => Encoding::Radiance {
            width,
            unit,
            alpha: AlphaEncoding::Premultiplied,
        },
        encoding => encoding,
    }
}

/// The part of `called` and its function, `parts` holding the function of each one before it in
/// `FunctionShader::calls`, its leaves read as `names` says.
fn add_part(
    composer: &mut WgslComposer,
    called: &Called,
    parts: &[PartFunction],
    leaves: &[FunctionLeaf],
    names: &LeafNames,
) -> Result<PartFunction> {
    let leaf_name = |index: usize| -> Result<String> {
        let leaf = (leaves.get(index)).with_internal_context(|| format!("no leaf {index}"))?;
        Ok(format!("{}{}", names.prefix, leaf.name))
    };
    match called {
        Called::Code {
            function,
            bound_functions,
            read,
        } => {
            let bound = (bound_functions.iter())
                .map(|(id, index)| Ok((id.as_str(), part_of(parts, *index)?)))
                .collect::<Result<Vec<_>>>()?;
            let main = add_placed_function(composer, function, &bound)?;
            let computed = function.computed_type();
            // A constant one called as a function ignores its arguments.
            let called = if computed.form != Form::Value || read.form == Form::Value {
                main
            } else {
                let wrapper = ValueFunctionType {
                    encoding: computed.encoding,
                    form: read.form.clone(),
                }
                .wgsl_function_returning("constant", "computed()")?;
                composer
                    .add_part(&wrapper, &[("computed", main)], &CodeEnvironment::none())?
                    .function("constant")?
            };
            let (called, encoding) = read_as_value_type(composer, called, computed.encoding, read)?;
            if encoding == read.encoding {
                return Ok(called);
            }
            let converted = conversion_wgsl(
                &encoding,
                &read.encoding,
                &format!("computed({})", read.wgsl_argument_list()?),
            )?;
            composer
                .add_part(
                    &read.wgsl_function_returning("converted", &converted)?,
                    &[("computed", called)],
                    &CodeEnvironment::none(),
                )?
                .function("converted")
        }
        Called::Constant { leaf, read } => {
            let constant = read.wgsl_function_returning(
                "constant",
                &format!("{}.{}", names.uniform_variable, leaf_name(*leaf)?),
            )?;
            composer
                .add_part(&constant, &[], &CodeEnvironment::none())?
                .function("constant")
        }
        Called::Sampled { leaf, read } => {
            let filter = match &leaves.get(*leaf).map(|leaf| &leaf.kind) {
                Some(LeafKind::Image { filter, .. }) => *filter,
                _ => return Err(utils::internal_error!("the leaf {leaf} is no image")),
            };
            let sampled = read.wgsl_function(
                "sampled",
                &sampled_body_wgsl(&leaf_name(*leaf)?, filter, &read.encoding)?,
            )?;
            composer
                .add_part(&sampled, &[], &CodeEnvironment::none())?
                .function("sampled")
        }
    }
}

/// The body of a function of the position `argument_0` reading the texture `texture` there,
/// placed as `HirImagePixels` places its pixels (`compiler::image::uv_of_position_wgsl`),
/// filtered as `filter` says, clamped to its edges, in premultiplied light, and returning it in
/// `encoding`.
fn sampled_body_wgsl(texture: &str, filter: ImageFilter, encoding: &Encoding) -> Result<String> {
    let position = argument_name(0);
    let uv = uv_of_position_wgsl(&position, "size");
    // The texture's rows go down, the 2D space's y up.
    let texture_uv = "vec2<f32>(uv.x, 1.0 - uv.y)";
    let filtered = match filter {
        ImageFilter::Hardware => format!(
            "    let filtered = textureSampleLevel({texture}, {}, {texture_uv}, 0.0);\n",
            sampler_name(texture)
        ),
        ImageFilter::ByHand => bilinear_filter_wgsl(texture, texture_uv, "0", str::to_owned),
    };
    let result = match (wgsl_type_of(encoding)?, encoding.alpha()) {
        // A fully transparent colour stays transparent black.
        ("vec4<f32>", Some(AlphaEncoding::Straight)) => {
            "vec4<f32>(filtered.rgb / max(filtered.a, 1e-20), filtered.a)"
        }
        ("vec4<f32>", _) => "filtered",
        ("vec3<f32>", _) => "filtered.xyz",
        ("vec2<f32>", _) => "filtered.xy",
        ("f32", _) => "filtered.x",
        (ty, _) => {
            return Err(unsupported_error!("reading an image of `{ty}`s"));
        }
    };
    Ok(format!(
        "let size = vec2<f32>(textureDimensions({texture}));\n    let uv = {uv};\n{filtered}    return {result};"
    ))
}

/// The part computing `function` where it is placed, each of its inputs bound to the function
/// `bound` names: its own code alone, or - where a function is lifted into an input or called by
/// the domain rule, or it is passed as a function of its role inputs - wrapped by an entry taking
/// the parameters it computes over. The entry keeps them in private variables of this instance,
/// which each input reads at the point its own UiNode is evaluated at wherever its code calls it -
/// inside a helper, a loop - without rewriting that code (`315-Lifting and the Domain Rule.md`).
fn add_placed_function(
    composer: &mut WgslComposer,
    function: &HirValueFunction,
    bound: &[(&str, PartFunction)],
) -> Result<PartFunction> {
    let is_applied = (function.inputs.iter()).any(|input| input.application != Application::Direct);
    if !is_applied && function.role_arguments.is_empty() {
        // Verified here, off the UI thread, by the composition that parses it anyway.
        let part = composer.add_part(function.wgsl(), bound, function.environment())?;
        return function.verify_signature(composer, &part);
    }
    let bound_to = |name: &str| {
        (bound.iter())
            .find(|(id, _)| *id == name)
            .map(|(_, part)| *part)
            .with_internal_context(|| format!("nothing is bound to `{name}`"))
    };
    let parameters = function.computed_type().parameter_value_types();
    let point = add_point_part(composer, &parameters)?;
    let getters = (0..parameters.len())
        .map(|index| point.function(&format!("point_{index}")))
        .collect::<Result<Vec<_>>>()?;
    // The getter of the `index`-th parameter, read by `input` as `read`.
    let getter = |index: usize, read: &ValueFunctionType, input: &str| {
        let value_type = *parameters
            .get(index)
            .with_internal_context(|| format!("no parameter for `{input}` to read"))?;
        if wgsl_type_of(&read.encoding)? != parameter_wgsl_type(value_type)? {
            return Err(unsupported_error!(
                "reading a parameter, a {}, as `{input}`, a {}",
                value_type.label(),
                read.encoding.value_type().label()
            ));
        }
        Ok(getters[index])
    };

    let mut author_bound = Vec::with_capacity(bound.len() + function.role_arguments.len());
    for input in &function.inputs {
        let name = input.id.as_str();
        let read_by_author = match input.application {
            Application::Direct => bound_to(name)?,
            Application::Lifted => {
                add_lifted_part(composer, input, bound_to(name)?, &parameters, &getters)?
            }
            // It reads the point its UiNode is evaluated at, what is wired then called at what
            // its code computes from it.
            Application::ByDomainRule => getter(0, &input.reads, name)?,
        };
        author_bound.push((name, read_by_author));
    }
    for (index, argument) in function.role_arguments.iter().enumerate() {
        author_bound.push((
            argument.id.as_str(),
            getter(index, &argument.reads, argument.id.as_str())?,
        ));
    }
    let part = composer.add_part(function.wgsl(), &author_bound, function.environment())?;
    let main = function.verify_signature(composer, &part)?;
    add_entry(composer, function, main, &point, &parameters, bound_to)
}

/// The part reading `input`'s lifted function, bound to `wired`, at the point its UiNode is
/// evaluated at: `getters` read each of the `parameters` it computes over.
fn add_lifted_part(
    composer: &mut WgslComposer,
    input: &ValueFunctionInput,
    wired: PartFunction,
    parameters: &[ValueType],
    getters: &[PartFunction],
) -> Result<PartFunction> {
    let read = input.wired_type()?;
    let indices = parameter_indices(parameters, &read.parameter_value_types())?;
    let names: Vec<String> = (0..indices.len())
        .map(|index| format!("lifted_argument_{index}"))
        .collect();
    let lifted = ValueFunctionType {
        encoding: read.encoding,
        form: Form::Value,
    }
    .wgsl_function_returning(
        "lifted",
        &format!(
            "wired({})",
            (names.iter().map(|name| format!("{name}()")))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    )?;
    let mut lifted_bound = vec![("wired", wired)];
    for (name, index) in names.iter().zip(indices) {
        let getter = *getters
            .get(index)
            .with_internal_context(|| format!("no getter of the parameter {index}"))?;
        lifted_bound.push((name.as_str(), getter));
    }
    composer
        .add_part(&lifted, &lifted_bound, &CodeEnvironment::none())?
        .function("lifted")
}

/// The entry of `function` placed, `main` computing it once its inputs are bound: it sets the
/// point of `point` from its arguments, the `parameters` it computes over, calls `main` at its
/// own, and calls the function wired into its domain input, bound by `bound_to`, at the result.
fn add_entry(
    composer: &mut WgslComposer,
    function: &HirValueFunction,
    main: PartFunction,
    point: &PartNames,
    parameters: &[ValueType],
    bound_to: impl Fn(&str) -> Result<PartFunction>,
) -> Result<PartFunction> {
    let computed = function.computed_type();
    let own_parameters = function.declared_type().parameter_value_types();
    let own_arguments = (parameter_indices(parameters, &own_parameters)?.into_iter())
        .map(argument_name)
        .collect::<Vec<_>>()
        .join(", ");
    let mut entry_bound = vec![("set_point", point.function("set_point")?), ("main", main)];
    let mut result = format!("main({own_arguments})");
    if let Some(input) = function.domain_input() {
        entry_bound.push(("wired", bound_to(input.id.as_str())?));
        result = format!("wired({result})");
    }
    let entry = computed.wgsl_function(
        "at",
        &format!(
            "set_point({}); return {result};",
            computed.wgsl_argument_list()?
        ),
    )?;
    composer
        .add_part(&entry, &entry_bound, &CodeEnvironment::none())?
        .function("at")
}

/// A part keeping a point of `parameters`, a private variable each: `set_point` sets them all,
/// `point_<index>` reads one.
fn add_point_part(composer: &mut WgslComposer, parameters: &[ValueType]) -> Result<PartNames> {
    let mut wgsl = String::new();
    let mut arguments = Vec::with_capacity(parameters.len());
    let mut assignments = String::new();
    for (index, value_type) in parameters.iter().enumerate() {
        let ty = parameter_wgsl_type(*value_type)?;
        wgsl += &format!(
            "var<private> point_value_{index}: {ty};
fn point_{index}() -> {ty} {{ return point_value_{index}; }}
"
        );
        let argument = argument_name(index);
        arguments.push(format!("{argument}: {ty}"));
        assignments += &format!("point_value_{index} = {argument}; ");
    }
    wgsl += &format!("fn set_point({}) {{ {assignments}}}", arguments.join(", "));
    composer.add_part(&wgsl, &[], &CodeEnvironment::none())
}

/// The index in `parameters`, those a node computes over, of each of `read`, those of a function
/// it reads: each ValueType's n-th one there, as lifting merges them (`slots::merged_form`).
fn parameter_indices(parameters: &[ValueType], read: &[ValueType]) -> Result<Vec<usize>> {
    let mut seen: HashMap<ValueType, usize> = HashMap::new();
    (read.iter())
        .map(|value_type| {
            let occurrence = seen.entry(*value_type).or_insert(0);
            let index = (parameters.iter().enumerate())
                .filter(|(_, parameter)| *parameter == value_type)
                .nth(*occurrence)
                .map(|(index, _)| index)
                .with_internal_context(|| {
                    format!("the node computes over no {} for it", value_type.label())
                })?;
            *occurrence += 1;
            Ok(index)
        })
        .collect()
}

/// The encoding a shape drawn is computed in: white inside, transparent outside.
const DRAWN_SHAPE_ENCODING: Encoding = Encoding::linear_float_color(AlphaEncoding::Premultiplied);

/// How a ValueFunction's code computing one ValueType is read as another ([`ValueRead::of`]).
enum ValueRead {
    /// Its values as they are, in its own encoding.
    AsComputed(Encoding),
    /// A shape drawn, in [`DRAWN_SHAPE_ENCODING`].
    Drawn,
}

impl ValueRead {
    /// How a ValueFunction computing `computed` is read as a `value_type`: as it is when of that
    /// ValueType - or of a colour ValueType read as another, which its encoding conversion shows
    /// as one - else as the step between the two ValueTypes says (`ValueTypeStep::between`): a
    /// shape drawn. Errs on a step no shader takes by itself: a conversion its wire chooses is a
    /// ValueFunction of its own (`convert_function_with`). Composed here rather than by
    /// `insert_conversions`, which runs once every ValueFunction is spliced
    /// (`308-Called and Inlined Scenes.md`).
    fn of(computed: &Encoding, value_type: ValueType) -> Result<Self> {
        let from = computed.value_type();
        if from == value_type || (from.is_color() && value_type.is_color()) {
            return Ok(ValueRead::AsComputed(*computed));
        }
        match ValueTypeStep::between(&from, &value_type) {
            Some(ValueTypeStep::Drawn) => Ok(ValueRead::Drawn),
            step => Err(unsupported_error!(
                "reading a function computing a {} as one computing a {}, through {step:?}",
                from.label(),
                value_type.label()
            )),
        }
    }

    fn encoding(&self) -> Encoding {
        match self {
            ValueRead::AsComputed(encoding) => *encoding,
            ValueRead::Drawn => DRAWN_SHAPE_ENCODING,
        }
    }
}

/// The encoding a ValueFunction computing `computed` gives once read as a `value_type`
/// ([`ValueRead::of`]), which is then converted to the encoding it is read in.
pub(crate) fn encoding_read_as(computed: &Encoding, value_type: ValueType) -> Result<Encoding> {
    Ok(ValueRead::of(computed, value_type)?.encoding())
}

/// `called`, computing `computed`, read as a value of `read`'s ValueType ([`ValueRead::of`]): the
/// part reading it so - itself, or a shape drawn antialiased over one pixel - and the encoding it
/// gives.
fn read_as_value_type(
    composer: &mut WgslComposer,
    called: PartFunction,
    computed: Encoding,
    read: &ValueFunctionType,
) -> Result<(PartFunction, Encoding)> {
    let encoding = match ValueRead::of(&computed, read.encoding.value_type())? {
        ValueRead::AsComputed(encoding) => return Ok((called, encoding)),
        ValueRead::Drawn => DRAWN_SHAPE_ENCODING,
    };
    let drawn_type = ValueFunctionType {
        encoding,
        form: read.form.clone(),
    };
    // The footprint, the width of its edge: a true distance moves by as much over it. Set by the
    // entry point, so the fill composes anywhere - in non-uniform control flow, in a compute
    // kernel - which a derivative here could not. The floor guards against a degenerate one.
    let coverage = "fn coverage(distance: f32) -> f32 { return clamp(0.5 - distance / max(footprint(), 1e-6), 0.0, 1.0); }";
    let drawn = drawn_type.wgsl_function_returning(
        "drawn",
        &format!("vec4f(coverage(computed({})))", read.wgsl_argument_list()?),
    )?;
    let drawn = composer
        .add_part(
            &format!("{coverage}\n{drawn}"),
            &[("computed", called)],
            &CodeEnvironment::none(),
        )?
        .function("drawn")?;
    Ok((drawn, encoding))
}

/// `expression`, a value of `from`, as one of `to`: in the same WGSL type, a change of width
/// alone is none in a shader.
fn conversion_wgsl(from: &Encoding, to: &Encoding, expression: &str) -> Result<String> {
    match EncodingConversion::between(from, to)? {
        EncodingConversion::Components if wgsl_type_of(from)? == wgsl_type_of(to)? => {
            Ok(expression.to_owned())
        }
        conversion => conversion.wgsl(expression),
    }
}

fn part_of(parts: &[PartFunction], index: usize) -> Result<PartFunction> {
    (parts.get(index).copied())
        .with_internal_context(|| format!("the function {index} calls one added after it"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::HirConstant;
    use crate::pin::{InputPinGroup, IntoOutputPin};
    use slots::prelude::NumberValue;
    use slots::{FloatWidth, InputKind, SlotId};

    const NUMBER: Encoding = Encoding::Number(FloatWidth::F32);

    fn single() -> ValueFunctionType {
        ValueFunctionType {
            encoding: NUMBER,
            form: Form::Value,
        }
    }

    fn of_a_position() -> ValueFunctionType {
        ValueFunctionType {
            encoding: NUMBER,
            form: Form::IMAGE,
        }
    }

    /// `a() + b()`, each wired to `wired`.
    fn sum_of_twice(
        graph: &mut IrGraph,
        wired: impl IntoOutputPin,
        input_type: ValueFunctionType,
    ) -> OutputPin<TypedAtConstruction> {
        let wired = wired.into_output_pin();
        let mut sum = HirValueFunction::new(
            "fn main(position: vec2f) -> f32 { return a() + b(); }",
            "main",
            of_a_position(),
            vec![
                (
                    SlotId::new("a").unwrap(),
                    input_type.clone(),
                    InputKind::Ordinary,
                ),
                (SlotId::new("b").unwrap(), input_type, InputKind::Ordinary),
            ],
            CodeEnvironment::none(),
        )
        .unwrap();
        sum.input_pin("a").unwrap().connect(wired.clone()).unwrap();
        sum.input_pin("b").unwrap().connect(wired).unwrap();
        graph.add_node(sum)
    }

    fn shader_of(graph: &IrGraph, root: OutputPin<TypedAtConstruction>) -> FunctionShader {
        read_as(graph, root, &of_a_position())
    }

    fn read_as(
        graph: &IrGraph,
        root: OutputPin<TypedAtConstruction>,
        read: &ValueFunctionType,
    ) -> FunctionShader {
        let mut pin = InputPin::new_typed("function", read.pin_type());
        pin.connect(root).unwrap();
        FunctionShader::of(graph, &pin, read, ImageFilter::ByHand).unwrap()
    }

    #[test]
    fn a_value_wired_into_two_inputs_is_one_field() {
        let mut graph = IrGraph::new();
        let value = graph.add_node(HirConstant::new(NumberValue(0.5)));
        let sum = sum_of_twice(&mut graph, value, single());
        assert_eq!(shader_of(&graph, sum).leaves().len(), 1);
    }

    #[test]
    fn a_function_read_twice_is_resolved_once() {
        let mut graph = IrGraph::new();
        let half = graph.add_node(
            HirValueFunction::new(
                "fn main() -> f32 { return 0.5; }",
                "main",
                single(),
                vec![],
                CodeEnvironment::none(),
            )
            .unwrap(),
        );
        let sum = sum_of_twice(&mut graph, half, single());
        let shader = shader_of(&graph, sum);
        assert_eq!(shader.calls.len(), 2);
        let composed = shader.compose(&[], |_, root| {
            Ok(format!(
                "@fragment fn main() -> @location(0) vec4f {{ return vec4f({root}(vec2f())); }}"
            ))
        });
        assert!(composed.is_ok(), "{:?}", composed.err());
    }

    fn of_a_position_computing(encoding: Encoding) -> ValueFunctionType {
        ValueFunctionType {
            encoding,
            form: Form::IMAGE,
        }
    }

    fn function_of_a_position(
        graph: &mut IrGraph,
        wgsl: &str,
        encoding: Encoding,
    ) -> OutputPin<TypedAtConstruction> {
        graph.add_node(
            HirValueFunction::new(
                wgsl,
                "main",
                of_a_position_computing(encoding),
                vec![],
                CodeEnvironment::none(),
            )
            .unwrap(),
        )
    }

    const COLOR: Encoding = Encoding::linear_float_color(AlphaEncoding::Premultiplied);

    /// Its fill reads the footprint, never a derivative, so it composes in a compute kernel.
    #[test]
    fn a_shape_drawn_needs_no_fragment_stage() {
        let mut graph = IrGraph::new();
        let disk = function_of_a_position(
            &mut graph,
            "fn main(position: vec2f) -> f32 { return length(position) - 0.5; }",
            Encoding::SignedDistance(FloatWidth::F32),
        );
        let drawn = read_as(&graph, disk, &of_a_position_computing(COLOR));
        assert!(drawn.fragment_stage_uses().unwrap().is_empty());
    }

    #[test]
    fn a_function_calling_a_derivative_needs_the_fragment_stage() {
        let mut graph = IrGraph::new();
        let edges = function_of_a_position(
            &mut graph,
            "fn main(position: vec2f) -> f32 { return dpdx(position.x); }",
            NUMBER,
        );
        let uses = shader_of(&graph, edges).fragment_stage_uses().unwrap();
        assert_eq!(uses.len(), 1);
        assert_eq!(uses[0].what, "dpdx");
    }

    /// Read where its caller binds it: inside an `if` reading the data, in a compute kernel whose
    /// uniform block and textures are its own.
    #[test]
    fn a_function_composes_into_a_compute_kernel_of_its_caller() {
        let mut graph = IrGraph::new();
        let disk = function_of_a_position(
            &mut graph,
            "fn main(position: vec2f) -> f32 { return length(position) - 0.5; }",
            Encoding::SignedDistance(FloatWidth::F32),
        );
        let shader = read_as(&graph, disk, &of_a_position_computing(COLOR));
        let prelude = format!(
            "struct Parameters {{ x: f32 }}\n@group(0) @binding(0) var<uniform> parameters: Parameters;\n@group(0) @binding(1) var<storage, read_write> out: array<vec4<f32>>;\n{}{}",
            footprint_wgsl(),
            conversions_wgsl()
        );
        let mut composer = WgslComposer::new(&prelude).unwrap();
        let names = LeafNames {
            uniform_variable: "parameters",
            prefix: "disk_",
        };
        let root = shader.add_to(&mut composer, &names).unwrap();
        let composed = composer.finish(|written| {
            Ok(format!(
                "@compute @workgroup_size(1) fn main() {{ {} = 0.01; if parameters.x > 0.0 {{ out[0] = {}(vec2f(parameters.x)); }} }}",
                written.prelude_item(FOOTPRINT_VARIABLE)?,
                written.function(root)?
            ))
        });
        assert!(composed.is_ok(), "{:?}", composed.err());
    }

    /// An image is a function of a position, read through a texture its caller binds.
    #[test]
    fn an_image_wired_is_read_through_a_texture() {
        use crate::gpu_helpers::HirBake;
        use slots::prelude::{ColorValue, ImageSizeValue};
        use utils::ImageSize;
        let mut graph = IrGraph::new();
        let image = {
            let mut bake = HirBake::new(of_a_position_computing(COLOR)).unwrap();
            let size = ImageSizeValue(ImageSize::new(4, 4).unwrap());
            bake.render_size
                .connect(graph.add_node(HirConstant::new(size)));
            (bake.function)
                .connect(graph.add_node(HirConstant::new(ColorValue::TRANSPARENT)))
                .unwrap();
            graph.add_node(bake).unwrap()
        };
        let read = of_a_position_computing(Encoding::linear_float_color(AlphaEncoding::Straight));
        let mut pin = InputPin::new_typed("function", read.pin_type());
        pin.connect(image.into_output_pin()).unwrap();
        for filter in [ImageFilter::ByHand, ImageFilter::Hardware] {
            let shader = FunctionShader::of(&graph, &pin, &read, filter).unwrap();
            assert!(matches!(
                shader.leaves(),
                [FunctionLeaf {
                    kind: LeafKind::Image { .. },
                    ..
                }]
            ));
            let composed = shader.compose(&[], |written, root| {
                Ok(format!(
                    "@fragment fn main(@builtin(position) pixel: vec4f) -> @location(0) vec4f {{ {} = 1.0; return {root}(pixel.xy); }}",
                    written.prelude_item(FOOTPRINT_VARIABLE)?
                ))
            });
            assert!(composed.is_ok(), "{filter:?}: {:?}", composed.err());
        }
    }
}
