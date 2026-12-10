//! A GL-hosted shader's reads of its image inputs made calls to functions of a position, so that
//! its host can give each input any function instead of a texture. Each read becomes a call to
//! one of three functions per input, declared as stubs ([`image_read_stubs_glsl`]) the host
//! replaces by the function it composes.
//!
//! Every read is at the base level, as a host without mipmaps samples one - VVISF, the ISF
//! reference: a read with a bias reads over the fragment's footprint, one picking a level or
//! gradients over one texel of the base level.
// TODO(Shadertoy) its channels are mipmapped: its rewrite will need reads picking their level.
// `ShaderToy.md` names the commits to restore them from.

use crate::ast::{
    self, Host as _, HostMut as _, Visit, Visitor, VisitorMut, ast as glsl_ast, binary, float,
    function_name, int,
};
use crate::{InitializerScope, rewrite_unshadowed_variables};
use std::collections::{HashMap, HashSet, VecDeque};
use utils::{Error, OptionExt as _, Result, ResultExt as _};

/// How [`rewrite_image_reads`] left the reads of one image input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageReads {
    /// Every read now calls the input's read functions. An input never read is rewritten too.
    Rewritten,
    /// Some reads left reading its texture, the image named as the shader wrote it: those the
    /// read functions cannot express, `reason` naming the first (`textureGather`), and, as
    /// [`UnexpressedReads`] says, every other one.
    ReadsItsTexture { reason: String },
    /// Every read left as it was: which image the shader reads there is unknown - the sampler
    /// put in an array, passed to an overloaded function, used as a value -, so its host binds
    /// the image itself, never a function of it.
    Untraceable { reason: String },
}

/// What [`rewrite_image_reads`] does with the other reads of an image some read of which its read
/// functions cannot express.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnexpressedReads {
    /// Rewritten all the same: only the reads they cannot express read the image's texture,
    /// which its host binds beside them.
    BesideTheReadFunctions,
    /// Every read of the image left reading its texture, as its host binds one.
    KeepEveryRead,
}

/// One of the three functions each image input's reads are rewritten into calls of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageReadFunction {
    /// `vec4 (vec2 uv)`: the image at the normalized coordinate `uv`, as the shader wrote it -
    /// its origin where the read's `TextureConvention` says -, over the fragment's own footprint.
    Read,
    /// `vec4 (vec2 uv, vec2 footprint_uv)`: the image at `uv` over a footprint given per axis, in
    /// uv units.
    ReadAt,
    /// `ivec2 ()`: the resolution of the image in pixels, its base level's: the only level, so a
    /// query of another, which GL leaves undefined past the last level, answers it too.
    Size,
}

impl ImageReadFunction {
    pub const ALL: [Self; 3] = [Self::Read, Self::ReadAt, Self::Size];

    /// Its name for the image `image`.
    pub fn name(self, image: &str) -> String {
        let function = match self {
            Self::Read => "read",
            Self::ReadAt => "read_at",
            Self::Size => "size",
        };
        format!("_coollab_{function}_{image}")
    }

    /// Its declaration for the image `image`, a stub returning anything.
    fn stub_glsl(self, image: &str) -> String {
        let name = self.name(image);
        match self {
            Self::Read => format!("vec4 {name}(vec2 uv) {{ return vec4(0.0); }}"),
            Self::ReadAt => {
                format!("vec4 {name}(vec2 uv, vec2 footprint_uv) {{ return vec4(0.0); }}")
            }
            Self::Size => format!("ivec2 {name}() {{ return ivec2(1); }}"),
        }
    }
}

/// The GLSL declaring the three read functions of the image `image` as stubs, to prepend to a
/// shader [`rewrite_image_reads`] rewrote.
pub fn image_read_stubs_glsl(image: &str) -> String {
    let stubs: Vec<String> = (ImageReadFunction::ALL.iter())
        .map(|function| function.stub_glsl(image))
        .collect();
    format!("\n{}\n", stubs.join("\n"))
}

/// Rewrites every read of each of `image_names` into calls to its read functions, as an
/// unshadowed name used as the sampler of a builtin read (`texture`, `textureLod`, `texelFetch`,
/// ...), in GL or Vulkan spelling. A function of the shader an input is passed to as a sampler is
/// specialized to it - `blur(img, uv)` becomes `_coollab_blur_of_img(uv)`, a copy of `blur` whose
/// sampler parameter is `img` - so its reads are the input's too. A read those functions cannot
/// express (`textureGather`) is left reading the input's texture, the input's other reads
/// rewritten or not as `unexpressed` says; an input whose sampler is untraceable (in an array,
/// passed to an overloaded or a builtin function, assigned, ...) keeps all its reads untouched.
/// Runs before the Y-flip of the reads left (`apply_imported_glsl_fixes`): the coordinates it
/// passes on are as the shader wrote them.
///
/// A read's level or bias is dropped, so an expression with a side effect there no longer runs.
///
/// Returns how each of `image_names` was left, in their order.
pub fn rewrite_image_reads(
    translation_unit: &mut ast::TranslationUnit,
    image_names: &[String],
    initializer_scope: InitializerScope,
    unexpressed: UnexpressedReads,
) -> Result<Vec<ImageReads>> {
    if image_names.is_empty() {
        return Ok(Vec::new());
    }
    // Scope is resolved once, by marking each unshadowed use with a name of its own: the two
    // walks below then see only those, with no scope to track.
    let markers: HashMap<String, usize> = image_names
        .iter()
        .enumerate()
        .map(|(index, image)| (marker_name(image), index))
        .collect();
    rewrite_unshadowed_variables(translation_unit, initializer_scope, |name| {
        image_names
            .iter()
            .any(|image| image == name)
            .then(|| ast::variable(&marker_name(name)))
    });

    let refusals = specialize_sampler_parameters(translation_unit, image_names, &markers)?;

    let mut classify = Classify {
        image_names,
        markers: &markers,
        usages: (refusals.into_iter())
            .map(|untraceable| Usage {
                untraceable,
                ..Usage::default()
            })
            .collect(),
    };
    translation_unit.visit(&mut classify);
    let reads: Vec<ImageReads> = classify
        .usages
        .into_iter()
        .map(Usage::into_image_reads)
        .collect();
    let rewritten: Vec<bool> = (reads.iter())
        .map(|reads| match (reads, unexpressed) {
            (ImageReads::Rewritten, _)
            | (ImageReads::ReadsItsTexture { .. }, UnexpressedReads::BesideTheReadFunctions) => {
                true
            }
            (ImageReads::ReadsItsTexture { .. }, UnexpressedReads::KeepEveryRead)
            | (ImageReads::Untraceable { .. }, _) => false,
        })
        .collect();

    let mut rewrite = Rewrite {
        image_names,
        markers: &markers,
        rewritten: &rewritten,
        needs_projected_uv_helper: false,
    };
    translation_unit.visit_mut(&mut rewrite);
    if rewrite.needs_projected_uv_helper {
        let helper = ast::parse(PROJECTED_UV_GLSL)
            .internal_context("parsing the built-in projective coordinate helper")?;
        translation_unit.0.splice(0..0, helper.0);
    }

    Ok(reads)
}

/// `textureProj`'s coordinate divided by its last component, whichever its size: the AST does
/// not know the type of an expression, GLSL's overloading does.
const PROJECTED_UV_FUNCTION: &str = "_coollab_projected_uv";
const PROJECTED_UV_GLSL: &str = r"
vec2 _coollab_projected_uv(vec3 coord) { return coord.xy / coord.z; }
vec2 _coollab_projected_uv(vec4 coord) { return coord.xy / coord.w; }
";

fn marker_name(image: &str) -> String {
    format!("_coollab_image_input_{image}")
}

fn marker_of(markers: &HashMap<String, usize>, expr: &glsl_ast::Expr) -> Option<usize> {
    let glsl_ast::ExprData::Variable(identifier) = &expr.content else {
        return None;
    };
    markers.get(identifier.content.0.as_str()).copied()
}

/// Replaces each call of a function of the shader passing an image (its marker) as a sampler with
/// a call of a copy of the function taking no such parameter, each use of it the image's marker:
/// `blur(img, uv)` becomes `_coollab_blur_of_img(uv)`, `blend(a, b, uv)` `_coollab_blend_of_a_b(uv)`
/// (suffixed `_2`, ... when the shader already has that name). One copy per function and images
/// passed to it, placed after the function it copies; a copy passing its image on to another
/// function specializes that one too. The original is kept, called by what is left.
///
/// Returns, for each image, why a call passing it could not be specialized: its function is
/// overloaded, and which overload it calls depends on types the AST does not know.
fn specialize_sampler_parameters(
    translation_unit: &mut ast::TranslationUnit,
    image_names: &[String],
    markers: &HashMap<String, usize>,
) -> Result<Vec<Option<String>>> {
    let mut passing = CalledWithAnImage {
        markers,
        functions: HashSet::new(),
    };
    translation_unit.visit(&mut passing);
    let definitions: Vec<(usize, glsl_ast::FunctionDefinition)> =
        (translation_unit.0.iter().enumerate())
            .filter_map(|(index, declaration)| match &declaration.content {
                glsl_ast::ExternalDeclarationData::FunctionDefinition(function) => {
                    Some((index, function.clone()))
                }
                _ => None,
            })
            .collect();
    // A copy only ever starts from a call passing an image itself.
    let is_called_with_an_image = |(_, definition): &(usize, glsl_ast::FunctionDefinition)| {
        let name = &definition.content.prototype.content.name.content.0;
        passing.functions.contains(name.as_str())
    };
    if !definitions.iter().any(is_called_with_an_image) {
        return Ok(vec![None; image_names.len()]);
    }
    let mut names = CollectNames::default();
    translation_unit.visit(&mut names);
    let mut specialize = Specialize {
        image_names,
        markers,
        definitions,
        copy_names: HashMap::new(),
        to_copy: VecDeque::new(),
        taken_names: names.names,
        refusals: HashMap::new(),
        error: None,
    };
    translation_unit.visit_mut(&mut specialize);

    let mut copies = Vec::new();
    while let Some(specialization) = specialize.to_copy.pop_front() {
        copies.push(specialize.copy(&specialization)?);
    }
    if let Some(error) = specialize.error {
        return Err(error);
    }
    copies.sort_by_key(|(copied, _)| *copied);
    let mut copies = copies.into_iter().peekable();
    for (index, declaration) in std::mem::take(&mut translation_unit.0)
        .into_iter()
        .enumerate()
    {
        translation_unit.0.push(declaration);
        while let Some((_, copy)) = copies.next_if(|(copied, _)| *copied == index) {
            translation_unit.0.extend(copy);
        }
    }
    let mut refusals = specialize.refusals;
    Ok((0..image_names.len())
        .map(|image| refusals.remove(&image))
        .collect())
}

/// The names of the functions some call passes an image (its marker) to.
struct CalledWithAnImage<'a> {
    markers: &'a HashMap<String, usize>,
    functions: HashSet<String>,
}

impl Visitor for CalledWithAnImage<'_> {
    fn visit_expr(&mut self, expr: &glsl_ast::Expr) -> Visit {
        if let glsl_ast::ExprData::FunCall(fun_identifier, arguments) = &expr.content
            && let Some(function) = function_name(fun_identifier)
            && (arguments.iter()).any(|argument| marker_of(self.markers, argument).is_some())
        {
            self.functions.insert(function.to_owned());
        }
        Visit::Children
    }
}

/// A function of the shader with an image passed for some of its sampler parameters.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Specialization {
    /// Into `Specialize::definitions`.
    definition: usize,
    /// In the order of the parameters.
    images: Vec<PassedImage>,
}

/// An image passed for a sampler parameter.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct PassedImage {
    /// The parameter's position.
    parameter: usize,
    /// Into the image names.
    image: usize,
}

/// What a call of a function, by its name and its number of arguments, calls.
enum CallTarget {
    /// A builtin, or a function the shader only declares.
    NotDefined,
    /// The function of the shader at this index of `Specialize::definitions`.
    Defined(usize),
    /// One of several functions of the shader, picked by types the AST does not know.
    Overloaded,
}

struct Specialize<'a> {
    image_names: &'a [String],
    markers: &'a HashMap<String, usize>,
    /// The function definitions of the shader as it wrote them, each with its index in the
    /// translation unit.
    definitions: Vec<(usize, glsl_ast::FunctionDefinition)>,
    copy_names: HashMap<Specialization, String>,
    /// The copies named whose definition is not made yet.
    to_copy: VecDeque<Specialization>,
    /// Every identifier of the shader and every copy's name, which a new copy's name must not be.
    taken_names: HashSet<String>,
    /// By image.
    refusals: HashMap<usize, String>,
    /// The first error met while visiting, which a visitor cannot return.
    error: Option<Error>,
}

impl Specialize<'_> {
    /// What a call of `function` with `arity` arguments calls.
    fn call_target(&self, function: &str, arity: usize) -> CallTarget {
        let mut candidates =
            (self.definitions.iter().enumerate()).filter(|(_, (_, definition))| {
                let prototype = &definition.content.prototype.content;
                prototype.name.content.0 == function && prototype.parameters.len() == arity
            });
        match (candidates.next(), candidates.next()) {
            (None, _) => CallTarget::NotDefined,
            (Some((definition, _)), None) => CallTarget::Defined(definition),
            (Some(_), Some(_)) => CallTarget::Overloaded,
        }
    }

    fn definition(&self, index: usize) -> Result<&(usize, glsl_ast::FunctionDefinition)> {
        (self.definitions.get(index))
            .with_internal_context(|| format!("no function definition {index}"))
    }

    fn image_name(&self, image: usize) -> Result<&str> {
        (self.image_names.get(image).map(String::as_str))
            .with_internal_context(|| format!("no image {image}"))
    }

    /// The name of the copy `specialization` names, queued to be made where it is new.
    fn name_and_queue_copy(&mut self, specialization: Specialization) -> Result<String> {
        if let Some(name) = self.copy_names.get(&specialization) {
            return Ok(name.clone());
        }
        let (_, definition) = self.definition(specialization.definition)?;
        let function = definition
            .content
            .prototype
            .content
            .name
            .content
            .0
            .to_string();
        let images = (specialization.images.iter())
            .map(|passed| self.image_name(passed.image))
            .collect::<Result<Vec<_>>>()?;
        let base = format!("_coollab_{function}_of_{}", images.join("_"));
        let mut name = base.clone();
        let mut suffix = 2;
        while self.taken_names.contains(&name) {
            name = format!("{base}_{suffix}");
            suffix += 1;
        }
        self.taken_names.insert(name.clone());
        self.copy_names.insert(specialization.clone(), name.clone());
        self.to_copy.push_back(specialization);
        Ok(name)
    }

    /// The copy `specialization` names, with the index of the function it copies, its own calls
    /// passing an image specialized in turn.
    fn copy(
        &mut self,
        specialization: &Specialization,
    ) -> Result<(usize, Vec<glsl_ast::ExternalDeclaration>)> {
        let (copied, mut function) = self.definition(specialization.definition)?.clone();
        let prototype = &mut function.content.prototype.content;
        let name = (self.copy_names.get(specialization))
            .internal_context("a copy made before it is named")?;
        prototype.name.content.0 = name.as_str().into();
        let mut marker_of_parameter = HashMap::new();
        for (position, parameter) in std::mem::take(&mut prototype.parameters)
            .into_iter()
            .enumerate()
        {
            match (specialization.images.iter()).find(|passed| passed.parameter == position) {
                Some(passed) => {
                    // An unnamed parameter is never used: there is nothing to replace.
                    if let glsl_ast::FunctionParameterDeclarationData::Named(_, declarator) =
                        &parameter.content
                    {
                        marker_of_parameter.insert(
                            declarator.content.ident.content.ident.content.0.to_string(),
                            marker_name(self.image_name(passed.image)?),
                        );
                    }
                }
                None => prototype.parameters.push(parameter),
            }
        }
        let mut copy = ast::TranslationUnit(vec![
            glsl_ast::ExternalDeclarationData::FunctionDefinition(function).into(),
        ]);
        // Strict GLSL scoping: the parameter is a name of the shader's own.
        rewrite_unshadowed_variables(&mut copy, InitializerScope::IncludesDeclaredNames, |name| {
            (marker_of_parameter.get(name)).map(|marker: &String| ast::variable(marker))
        });
        copy.visit_mut(self);
        Ok((copied, copy.0))
    }
}

impl VisitorMut for Specialize<'_> {
    fn visit_expr(&mut self, expr: &mut glsl_ast::Expr) -> Visit {
        let glsl_ast::ExprData::FunCall(fun_identifier, arguments) = &expr.content else {
            return Visit::Children;
        };
        let Some(function) = function_name(fun_identifier) else {
            return Visit::Children;
        };
        let images: Vec<PassedImage> = (arguments.iter().enumerate())
            .filter_map(|(parameter, argument)| {
                (marker_of(self.markers, argument)).map(|image| PassedImage { parameter, image })
            })
            .collect();
        if images.is_empty() {
            return Visit::Children;
        }
        let definition = match self.call_target(function, arguments.len()) {
            CallTarget::Defined(definition) => definition,
            // A builtin read, or a use `Classify` refuses.
            CallTarget::NotDefined => return Visit::Children,
            CallTarget::Overloaded => {
                for passed in &images {
                    (self.refusals.entry(passed.image)).or_insert_with(|| {
                        format!("passed to the function `{function}`, which is overloaded")
                    });
                }
                return Visit::Children;
            }
        };
        let arguments_left = (arguments.iter().enumerate())
            .filter(|(position, _)| !images.iter().any(|passed| passed.parameter == *position))
            .map(|(_, argument)| argument.clone())
            .collect();
        match self.name_and_queue_copy(Specialization { definition, images }) {
            Ok(name) => *expr = ast::function_call(&name, arguments_left),
            Err(error) => {
                self.error.get_or_insert(error);
            }
        }
        // Into the arguments left, which may hold calls to specialize too.
        Visit::Children
    }
}

#[derive(Default)]
struct CollectNames {
    names: HashSet<String>,
}

impl Visitor for CollectNames {
    fn visit_identifier(&mut self, identifier: &glsl_ast::Identifier) -> Visit {
        self.names.insert(identifier.content.0.to_string());
        Visit::Children
    }
}

#[derive(Clone, Default)]
struct Usage {
    /// Every use.
    uses: usize,
    /// The uses that are an argument of a call, which the call accounted for: a use it did not is
    /// in some other expression.
    call_arguments: usize,
    /// The first use making which image the sampler is unknown.
    untraceable: Option<String>,
    /// The first read the read functions cannot express.
    unexpressed: Option<String>,
}

impl Usage {
    fn into_image_reads(self) -> ImageReads {
        match (self.untraceable, self.unexpressed) {
            (Some(reason), _) => ImageReads::Untraceable { reason },
            (None, _) if self.uses > self.call_arguments => ImageReads::Untraceable {
                reason: "used as a value (assigned, indexed, in a ternary...), not read".to_owned(),
            },
            (None, Some(reason)) => ImageReads::ReadsItsTexture { reason },
            (None, None) => ImageReads::Rewritten,
        }
    }
}

struct Classify<'a> {
    image_names: &'a [String],
    markers: &'a HashMap<String, usize>,
    usages: Vec<Usage>,
}

impl Visitor for Classify<'_> {
    fn visit_expr(&mut self, expr: &glsl_ast::Expr) -> Visit {
        match &expr.content {
            glsl_ast::ExprData::Variable(_) => {
                if let Some(usage) =
                    (marker_of(self.markers, expr)).and_then(|image| self.usages.get_mut(image))
                {
                    usage.uses += 1;
                }
            }
            glsl_ast::ExprData::FunCall(fun_identifier, arguments) => {
                let function = function_name(fun_identifier);
                for (index, argument) in arguments.iter().enumerate() {
                    // Every marker is of an image, which has its usage.
                    let Some((image_name, usage)) =
                        (marker_of(self.markers, argument)).and_then(|image| {
                            Some((self.image_names.get(image)?, self.usages.get_mut(image)?))
                        })
                    else {
                        continue;
                    };
                    usage.call_arguments += 1;
                    let read = function
                        .filter(|_| index == 0)
                        .and_then(|function| rewritten_read(function, image_name, &arguments[1..]));
                    match (read, function) {
                        (Some(_), _) => {}
                        (None, Some(function)) if index == 0 && is_builtin_read(function) => {
                            (usage.unexpressed).get_or_insert_with(|| {
                                format!("read by `{function}`, which no read function expresses")
                            });
                        }
                        (None, Some(function)) => {
                            (usage.untraceable).get_or_insert_with(|| {
                                format!("passed to the function `{function}`")
                            });
                        }
                        (None, None) => {
                            (usage.untraceable)
                                .get_or_insert_with(|| "passed to an array constructor".to_owned());
                        }
                    }
                }
            }
            _ => {}
        }
        Visit::Children
    }
}

/// A builtin of GLSL reading a texture or querying one, rather than a function of the shader.
fn is_builtin_read(function: &str) -> bool {
    function.starts_with("texture") || function.starts_with("texel")
}

struct Rewrite<'a> {
    image_names: &'a [String],
    markers: &'a HashMap<String, usize>,
    /// By image, whether its reads the read functions express are rewritten.
    rewritten: &'a [bool],
    needs_projected_uv_helper: bool,
}

impl VisitorMut for Rewrite<'_> {
    fn visit_expr(&mut self, expr: &mut glsl_ast::Expr) -> Visit {
        let replacement = match &expr.content {
            glsl_ast::ExprData::FunCall(fun_identifier, arguments) => arguments
                .first()
                .and_then(|sampler| marker_of(self.markers, sampler))
                .filter(|image| self.rewritten.get(*image).copied().unwrap_or(false))
                .zip(function_name(fun_identifier))
                .and_then(|(image, function)| {
                    let image_name = self.image_names.get(image)?;
                    let read = rewritten_read(function, image_name, &arguments[1..])?;
                    self.needs_projected_uv_helper |= is_projective(function);
                    Some(read)
                }),
            // A use left reading the input's texture, given its name back.
            glsl_ast::ExprData::Variable(_) => (marker_of(self.markers, expr))
                .and_then(|image| self.image_names.get(image))
                .map(|name| ast::variable(name)),
            _ => None,
        };
        if let Some(replacement) = replacement {
            *expr = replacement;
        }
        // Descends into the replacement, which holds the read's arguments: a read nested in one
        // is rewritten too.
        Visit::Children
    }
}

fn is_projective(function: &str) -> bool {
    matches!(function, "textureProj" | "texture2DProj")
}

/// The call of the read functions of `image` that the builtin `function` reading it with
/// `arguments` (the sampler left out) becomes; `None` for a function, or a number of arguments,
/// that has none. A level or a bias is dropped: the base level is the only one.
fn rewritten_read(
    function: &str,
    image: &str,
    arguments: &[glsl_ast::Expr],
) -> Option<glsl_ast::Expr> {
    let read = |uv| ast::function_call(&ImageReadFunction::Read.name(image), vec![uv]);
    let size = || ast::function_call(&ImageReadFunction::Size.name(image), Vec::new());
    // The size of a texel of the base level, in uv units, is 1 over this.
    let base_resolution = || ast::function_call("vec2", vec![size()]);
    // Over one base texel rather than the fragment's footprint: a read that picked its level may
    // run where derivatives are undefined (non-uniform control flow, a loop).
    let read_base_texel = |uv| {
        ast::function_call(
            &ImageReadFunction::ReadAt.name(image),
            vec![
                uv,
                binary(glsl_ast::BinaryOpData::Div, float(1.0), base_resolution()),
            ],
        )
    };
    let fetch = |texel: glsl_ast::Expr| {
        let center = binary(
            glsl_ast::BinaryOpData::Add,
            ast::function_call("vec2", vec![texel]),
            float(0.5),
        );
        read_base_texel(binary(
            glsl_ast::BinaryOpData::Div,
            center,
            base_resolution(),
        ))
    };
    let offset_uv = |uv: &glsl_ast::Expr, offset: &glsl_ast::Expr| {
        binary(
            glsl_ast::BinaryOpData::Add,
            uv.clone(),
            binary(
                glsl_ast::BinaryOpData::Div,
                ast::function_call("vec2", vec![offset.clone()]),
                base_resolution(),
            ),
        )
    };
    let projected =
        |coord: &glsl_ast::Expr| ast::function_call(PROJECTED_UV_FUNCTION, vec![coord.clone()]);

    Some(match (function, arguments) {
        ("texture" | "texture2D", [uv] | [uv, _]) => read(uv.clone()),
        ("textureLod" | "texture2DLod" | "texture2DLodEXT", [uv, _])
        | ("textureGrad" | "texture2DGradEXT", [uv, _, _]) => read_base_texel(uv.clone()),
        ("texelFetch", [texel, _]) => fetch(texel.clone()),
        ("texelFetchOffset", [texel, _, offset]) => fetch(binary(
            glsl_ast::BinaryOpData::Add,
            texel.clone(),
            offset.clone(),
        )),
        ("textureOffset", [uv, offset] | [uv, offset, _]) => read(offset_uv(uv, offset)),
        ("textureProj" | "texture2DProj", [coord] | [coord, _]) => read(projected(coord)),
        // Pixel coordinates.
        ("texture2DRect", [texel]) => read(binary(
            glsl_ast::BinaryOpData::Div,
            texel.clone(),
            base_resolution(),
        )),
        ("textureSize", [_]) => size(),
        ("textureQueryLevels", []) => int(1),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rewrite(code: &str, images: &[&str]) -> (String, Vec<ImageReads>) {
        rewrite_leaving(code, images, UnexpressedReads::BesideTheReadFunctions)
    }

    fn rewrite_leaving(
        code: &str,
        images: &[&str],
        unexpressed: UnexpressedReads,
    ) -> (String, Vec<ImageReads>) {
        let mut translation_unit = ast::parse(code).unwrap();
        let images: Vec<String> = images.iter().map(|image| (*image).to_owned()).collect();
        let reads = rewrite_image_reads(
            &mut translation_unit,
            &images,
            InitializerScope::IncludesDeclaredNames,
            unexpressed,
        )
        .unwrap();
        (ast::emit(&translation_unit), reads)
    }

    fn rewrite_body(body: &str) -> (String, ImageReads) {
        let (code, mut reads) = rewrite(&format!("void main() {{ {body} }}"), &["img"]);
        (code, reads.remove(0))
    }

    fn compact(code: &str) -> String {
        code.chars()
            .filter(|character| !character.is_whitespace())
            .collect()
    }

    /// `template` with the names of `img`'s read functions in place of `{read}`, `{read_at}` and
    /// `{size}`, and of `other`'s first in place of `{read_other}`.
    fn named(template: &str) -> String {
        let mut named = template.replace("{read_other}", &ImageReadFunction::Read.name("other"));
        for (placeholder, function) in [
            ("{read_at}", ImageReadFunction::ReadAt),
            ("{read}", ImageReadFunction::Read),
            ("{size}", ImageReadFunction::Size),
        ] {
            named = named.replace(placeholder, &function.name("img"));
        }
        named
    }

    /// Asserts `body`'s reads of `img` were rewritten into code holding `expected` ([`named`],
    /// whitespace ignored), and that no read of `img` is left.
    fn assert_rewritten(body: &str, expected: &str) {
        let (code, reads) = rewrite_body(body);
        assert_eq!(reads, ImageReads::Rewritten, "{code}");
        assert!(
            compact(&code).contains(&compact(&named(expected))),
            "{code}"
        );
        assert!(!code.contains("(img"), "{code}");
        assert!(ast::parse(&code).is_ok(), "{code}");
    }

    /// Asserts `body`'s sampler `img` is untraceable, every read of it left as it was.
    fn assert_untraceable(body: &str) {
        let (code, reads) = rewrite_body(body);
        assert!(
            matches!(reads, ImageReads::Untraceable { .. }),
            "{reads:?} {code}"
        );
        assert!(!code.contains("_coollab"), "{code}");
    }

    #[test]
    fn texture_reads_at_the_fragments_footprint() {
        assert_rewritten("vec4 c = texture(img, uv);", "{read}(uv)");
        assert_rewritten("vec4 c = texture2D(img, uv);", "{read}(uv)");
    }

    /// A bias picks among levels a host without mipmaps has none of.
    #[test]
    fn a_bias_is_dropped() {
        assert_rewritten("vec4 c = texture(img, uv, 2.0);", "{read}(uv)");
        assert_rewritten(
            "vec4 c = textureOffset(img, uv, ivec2(1, 0), 1.0);",
            "{read}(uv + vec2(ivec2(1, 0)) / vec2({size}()))",
        );
    }

    /// A level picked, by `textureLod` or by gradients, reads the base level over one of its
    /// texels.
    #[test]
    fn a_level_picked_reads_a_texel_of_the_base_level() {
        for body in [
            "vec4 c = textureLod(img, uv, 2.0);",
            "vec4 c = texture2DLodEXT(img, uv, 2.0);",
            "vec4 c = textureGrad(img, uv, dx, dy);",
        ] {
            assert_rewritten(body, "{read_at}(uv, 1. / vec2({size}()))");
        }
    }

    #[test]
    fn texel_fetch_reads_the_texel_center_of_the_base_level() {
        assert_rewritten(
            "vec4 c = texelFetch(img, p, 1);",
            "{read_at}((vec2(p) + 0.5) / vec2({size}()), 1. / vec2({size}()))",
        );
    }

    #[test]
    fn texel_fetch_offset_fetches_the_offset_texel() {
        assert_rewritten(
            "vec4 c = texelFetchOffset(img, p, 0, ivec2(1, 0));",
            "vec2(p + ivec2(1, 0))",
        );
    }

    #[test]
    fn texture_offset_shifts_by_base_texels() {
        assert_rewritten(
            "vec4 c = textureOffset(img, uv, ivec2(1, 0));",
            "{read}(uv + vec2(ivec2(1, 0)) / vec2({size}()))",
        );
    }

    #[test]
    fn texture_proj_divides_by_the_last_component() {
        let (code, _) = rewrite_body("vec4 c = textureProj(img, v);");
        assert!(
            compact(&code).contains(&named("{read}(_coollab_projected_uv(v))")),
            "{code}"
        );
        assert!(code.contains("vec2 _coollab_projected_uv(vec3"), "{code}");
    }

    #[test]
    fn texture_2d_rect_reads_pixel_coordinates() {
        assert_rewritten(
            "vec4 c = texture2DRect(img, p);",
            "{read}(p / vec2({size}()))",
        );
    }

    /// At any level: the base level is the only one.
    #[test]
    fn texture_size_calls_the_size_function() {
        assert_rewritten("ivec2 s = textureSize(img, 0);", "{size}()");
        assert_rewritten("ivec2 s = textureSize(img, 2);", "{size}()");
    }

    #[test]
    fn texture_query_levels_is_one() {
        assert_rewritten("int n = textureQueryLevels(img);", "int n = 1;");
    }

    #[test]
    fn a_read_nested_in_a_reads_argument_is_rewritten_too() {
        let (code, reads) = rewrite(
            "void main() { vec4 c = texture(img, texture(other, uv).xy); }",
            &["img", "other"],
        );
        assert!(
            reads
                .iter()
                .all(|reads| matches!(reads, ImageReads::Rewritten)),
            "{reads:?}"
        );
        assert!(
            compact(&code).contains(&named("{read}({read_other}(uv)")),
            "{code}"
        );
    }

    #[test]
    fn a_shadowed_name_is_left_alone() {
        let (code, reads) = rewrite_body("vec4 img = vec4(0.); vec4 c = texture(img, uv);");
        assert_eq!(reads, ImageReads::Rewritten);
        assert!(code.contains("texture(img, uv)"), "{code}");
        assert!(!code.contains("_coollab"), "{code}");
    }

    /// The functions `code` defines, by name, each as its GLSL without whitespace.
    fn functions(code: &str) -> Vec<(String, String)> {
        let translation_unit = ast::parse(code).unwrap();
        (translation_unit.0.iter())
            .filter_map(|declaration| match &declaration.content {
                glsl_ast::ExternalDeclarationData::FunctionDefinition(function) => Some((
                    function
                        .content
                        .prototype
                        .content
                        .name
                        .content
                        .0
                        .to_string(),
                    compact(&ast::emit(&ast::TranslationUnit(vec![declaration.clone()]))),
                )),
                _ => None,
            })
            .collect()
    }

    /// The names of the functions of `code` holding `expected` ([`named`], whitespace ignored).
    fn functions_holding(code: &str, expected: &str) -> Vec<String> {
        (functions(code).into_iter())
            .filter(|(_, function)| function.contains(&compact(&named(expected))))
            .map(|(name, _)| name)
            .collect()
    }

    /// How many times `function` is called in `code`'s `main`.
    fn calls_in_main(code: &str, function: &str) -> usize {
        let (_, main) = (functions(code).into_iter())
            .find(|(name, _)| name == "main")
            .unwrap();
        main.matches(&format!("{function}(")).count()
    }

    fn assert_all_rewritten(reads: &[ImageReads], code: &str) {
        assert!(
            reads
                .iter()
                .all(|reads| matches!(reads, ImageReads::Rewritten)),
            "{reads:?} {code}"
        );
    }

    #[test]
    fn a_sampler_passed_to_a_function_is_specialized_to_the_image_its_reads_rewritten() {
        let (code, reads) = rewrite(
            r"vec4 blur(sampler2D s, vec2 p) { return texture(s, p) + textureLod(s, p, 1.); }
              void main() { vec4 c = texture(img, uv) + blur(img, uv); }",
            &["img"],
        );
        assert_eq!(reads, vec![ImageReads::Rewritten], "{code}");
        let [copy] = functions_holding(&code, "{read}(p)").try_into().unwrap();
        assert!(
            functions_holding(&code, "{read_at}(p,").contains(&copy),
            "{code}"
        );
        assert_eq!(calls_in_main(&code, &copy), 1, "{code}");
        assert!(compact(&code).contains(&format!("{copy}(uv)")), "{code}");
        assert!(!code.contains("(img"), "{code}");
    }

    #[test]
    fn a_function_called_twice_with_one_image_is_specialized_once() {
        let (code, reads) = rewrite(
            r"vec4 blur(sampler2D s, vec2 p) { return texture(s, p); }
              void main() { vec4 c = blur(img, uv) + blur(img, uv * 2.); }",
            &["img"],
        );
        assert_all_rewritten(&reads, &code);
        let [copy] = functions_holding(&code, "{read}(p)").try_into().unwrap();
        assert_eq!(calls_in_main(&code, &copy), 2, "{code}");
    }

    #[test]
    fn a_function_called_with_two_images_is_specialized_once_for_each() {
        let (code, reads) = rewrite(
            r"vec4 blur(sampler2D s, vec2 p) { return texture(s, p); }
              void main() { vec4 c = blur(img, uv) + blur(other, uv); }",
            &["img", "other"],
        );
        assert_all_rewritten(&reads, &code);
        let [img_copy] = functions_holding(&code, "{read}(p)").try_into().unwrap();
        let [other_copy] = functions_holding(&code, "{read_other}(p)")
            .try_into()
            .unwrap();
        assert_ne!(img_copy, other_copy);
        assert_eq!(calls_in_main(&code, &img_copy), 1, "{code}");
        assert_eq!(calls_in_main(&code, &other_copy), 1, "{code}");
    }

    #[test]
    fn a_function_taking_two_samplers_is_specialized_per_pair_of_images() {
        let (code, reads) = rewrite(
            r"vec4 blend(sampler2D a, sampler2D b, vec2 p) { return texture(a, p) - texture(b, p); }
              void main() { vec4 c = blend(img, other, uv) + blend(other, img, uv); }",
            &["img", "other"],
        );
        assert_all_rewritten(&reads, &code);
        let img_first = functions_holding(&code, "{read}(p) - {read_other}(p)");
        let other_first = functions_holding(&code, "{read_other}(p) - {read}(p)");
        let ([img_first], [other_first]) = (img_first.as_slice(), other_first.as_slice()) else {
            panic!("{code}")
        };
        assert_eq!(calls_in_main(&code, img_first), 1, "{code}");
        assert_eq!(calls_in_main(&code, other_first), 1, "{code}");
    }

    #[test]
    fn a_sampler_passed_on_to_another_function_specializes_it_too() {
        let (code, reads) = rewrite(
            r"vec4 tap(sampler2D t, vec2 p) { return texture(t, p); }
              vec4 blur(sampler2D s, vec2 p) { return tap(s, p) + tap(s, p + 0.1); }
              void main() { vec4 c = blur(img, uv); }",
            &["img"],
        );
        assert_all_rewritten(&reads, &code);
        let [tap_copy] = functions_holding(&code, "{read}(p)").try_into().unwrap();
        let [blur_copy] = functions_holding(&code, &format!("{tap_copy}(p + 0.1)"))
            .try_into()
            .unwrap();
        assert_eq!(calls_in_main(&code, &blur_copy), 1, "{code}");
        assert!(!code.contains("(img"), "{code}");
    }

    #[test]
    fn a_parameter_named_as_another_input_reads_the_image_passed() {
        let (code, reads) = rewrite(
            r"vec4 blur(sampler2D img, vec2 p) { return texture(img, p); }
              void main() { vec4 c = blur(other, uv); }",
            &["img", "other"],
        );
        assert_all_rewritten(&reads, &code);
        assert_eq!(
            functions_holding(&code, "{read_other}(p)").len(),
            1,
            "{code}"
        );
        assert!(functions_holding(&code, "{read}(p)").is_empty(), "{code}");
    }

    #[test]
    fn a_sampler_argument_that_is_no_input_stays_a_parameter() {
        let (code, reads) = rewrite(
            r"uniform sampler2D noise;
              vec4 blend(sampler2D a, sampler2D b, vec2 p) { return texture(a, p) * texture(b, p); }
              void main() { vec4 c = blend(img, noise, uv); }",
            &["img"],
        );
        assert_all_rewritten(&reads, &code);
        let [copy] = functions_holding(&code, "{read}(p) * texture(b, p)")
            .try_into()
            .unwrap();
        assert!(
            compact(&code).contains(&format!("{copy}(noise,uv)")),
            "{code}"
        );
    }

    /// A read no read function expresses reads the image's texture, in a function specialized to
    /// it too; the other reads are rewritten beside it.
    #[test]
    fn a_read_not_expressible_reads_the_texture_beside_the_read_functions() {
        let (code, mut reads) = rewrite(
            r"vec4 gather(sampler2D s, vec2 p) { return textureGather(s, p); }
              void main() { vec4 c = texture(img, uv) + gather(img, uv) + textureGather(img, uv); }",
            &["img"],
        );
        let reads = reads.remove(0);
        let ImageReads::ReadsItsTexture { reason } = reads else {
            panic!("{reads:?} {code}")
        };
        assert!(reason.contains("textureGather"), "{reason}");
        assert!(compact(&code).contains(&named("{read}(uv)")), "{code}");
        assert!(!code.contains("texture(img"), "{code}");
        assert!(code.contains("textureGather(img, p)"), "{code}");
        assert!(code.contains("textureGather(img, uv)"), "{code}");
    }

    /// Keeping every read of an image some read of which reads its texture, as a host binding it
    /// as a texture does.
    #[test]
    fn a_read_not_expressible_may_keep_every_read_a_texture() {
        let (code, mut reads) = rewrite_leaving(
            "void main() { vec4 c = texture(img, uv) + textureGather(img, uv); }",
            &["img"],
            UnexpressedReads::KeepEveryRead,
        );
        let reads = reads.remove(0);
        assert!(
            matches!(reads, ImageReads::ReadsItsTexture { .. }),
            "{reads:?} {code}"
        );
        assert!(code.contains("texture(img, uv)"), "{code}");
        assert!(!code.contains("_coollab"), "{code}");
    }

    #[test]
    fn a_sampler_passed_to_an_overloaded_function_is_untraceable() {
        let (code, mut reads) = rewrite(
            r"vec4 blur(sampler2D s, vec2 p) { return texture(s, p); }
              vec4 blur(sampler2D s, vec3 p) { return texture(s, p.xy); }
              void main() { vec4 c = texture(img, uv) + blur(img, uv); }",
            &["img"],
        );
        let reads = reads.remove(0);
        let ImageReads::Untraceable { reason } = reads else {
            panic!("{reads:?}")
        };
        assert!(reason.contains("blur"), "{reason}");
        assert!(code.contains("blur(img, uv)"), "{code}");
        assert!(!code.contains("_coollab"), "{code}");
    }

    #[test]
    fn a_sampler_in_an_array_is_untraceable() {
        assert_untraceable(
            "sampler2D both[2] = sampler2D[2](img, img); vec4 c = texture(img, uv);",
        );
    }

    #[test]
    fn a_use_as_a_value_is_untraceable() {
        assert_untraceable("vec4 c = texture(img, uv); sampler2D s = img;");
    }

    /// Untraceable wins over a read no read function expresses: nothing is rewritten.
    #[test]
    fn an_untraceable_sampler_read_by_texture_gather_keeps_every_read() {
        assert_untraceable("vec4 c = textureGather(img, uv); sampler2D s = img;");
    }

    #[test]
    fn an_input_never_read_is_rewritten_with_no_reads() {
        let (_, reads) = rewrite_body("vec4 c = vec4(0.);");
        assert_eq!(reads, ImageReads::Rewritten);
    }

    /// The stubs and every rewritten form lower through naga's GLSL front end.
    #[test]
    fn the_stubs_and_the_rewritten_reads_lower_through_naga() {
        let (code, _) = rewrite(
            r"layout(location = 0) in vec2 uv;
              layout(location = 0) out vec4 color;
              vec4 tap(sampler2D t, vec2 p) { return texture(t, p); }
              vec4 blur(sampler2D s, vec2 p) { return tap(s, p) + textureLod(s, p, 1.0); }
              void main() {
                  ivec2 p = ivec2(uv * 8.0);
                  color = texture(img, uv) + texture(img, uv, 1.0) + textureLod(img, uv, 2.0)
                      + textureGrad(img, uv, dFdx(uv), dFdy(uv)) + texelFetch(img, p, 0)
                      + texelFetchOffset(img, p, 1, ivec2(1, 0)) + textureOffset(img, uv, ivec2(1, 0))
                      + textureProj(img, vec3(uv, 1.0)) + textureProj(img, vec4(uv, 0.0, 1.0))
                      + vec4(vec2(textureSize(img, 0)), float(textureQueryLevels(img)), 0.0)
                      + blur(img, uv);
              }",
            &["img"],
        );
        let shader = format!("#version 450\n{}\n{code}", image_read_stubs_glsl("img"));
        if let Err(error) = crate::glsl_to_naga_module(
            &shader,
            naga::ShaderStage::Fragment,
            naga::FastHashMap::default(),
        ) {
            panic!("{error}");
        }
    }
}
