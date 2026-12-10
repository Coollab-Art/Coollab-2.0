//! ISF compilation orchestrator: an ISF's shader source (+ optional vertex
//! shader) driven through the stages declared below into a graph
//! ([`add_isf_nodes`]), its passes' shaders compiled on slices of the task
//! building it.

use super::glsl_transforms::{expand_image_macros_into_reads, isf_v1_to_v2};
use super::inputs::{
    ISF_BUILTINS, add_imported_images, add_isf_audio_inputs, add_isf_image_inputs,
    add_pass_value_inputs,
};
use super::parse as isf;
use super::pass_nodes::{IsfExpansion, RenderSizeKey, compute_render_size_fields, render_size_key};
use super::pass_shaders::Passes;
use super::shader_code::ShaderCodeBuilder;
use compiler::gpu_helpers::ValueRead;
use compiler::hir_graph::HirGraph;
use compiler::image::flat_color_initial;
use compiler::ir::*;
use compiler::pin::*;
use compiler::{GlslUniformBlock, RoleProducers};
use runtime::operations::prelude::*;
use scene_format::FileOnDisk;
use shader_utils::{
    ImageReads, InitializerScope, apply_imported_glsl_fixes, ast, has_varying_declarations,
    rewrite_image_reads, sampler_binding_name, texture_binding_name, unshadowed_variables_read,
};
use slots::prelude::ColorValue;
use slots::{AcceptedEncodings, AppliedInput, Format, InheritedRole, InputKind};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::num::NonZeroUsize;
use tasks::TaskContext;
use tracing::instrument;
use utils::{Error, OptionExt, Result, ResultExt, contains_keyword, unsupported_error, user_error};

/// Bind group index for the shared group (the single UBO + input images/audio).
pub(super) const SHARED_BIND_GROUP: u32 = 0;
/// Bind group index for the per-pass group (named buffer textures only - no UBO).
pub(super) const PER_PASS_BIND_GROUP: u32 = 1;

// The per-image GLSL names this codegen authors - the single source of the
// convention, beside the texture and sampler bindings' names every GL-hosted
// shader shares (`shader_utils::texture_binding_name`). The resource tables
// (`pass_nodes`) and the macro expansion (`glsl_transforms`) must produce
// these exact identifiers.
pub(super) fn size_field_name(image: &str) -> String {
    format!("{image}CoollabSize")
}
pub(super) fn sample_function_name(image: &str) -> String {
    format!("_coollab_sample_{image}")
}
pub(super) fn norm_pixel_function_name(image: &str) -> String {
    format!("_coollab_img_norm_pixel_{image}")
}
pub(super) fn pixel_function_name(image: &str) -> String {
    format!("_coollab_img_pixel_{image}")
}

/// The producers of the scene's parameters: what its caller passes.
pub(crate) struct IsfParameters {
    /// Each ISF input's, by its ISF name.
    pub inputs: HashMap<String, OutputPin<TypedAtConstruction>>,
    /// The render size always, the date when the code reads `DATE`.
    pub roles: RoleProducers,
    /// How the code of each ISF input reads what is wired into it, by its ISF name: whether it
    /// plays an archetype's input part, and the function it applies by type, if any.
    pub applications: HashMap<String, (InputKind, Option<AppliedInput>)>,
    /// The value INPUTS its code reads as a Brick's are read, data or code, by their ISF names:
    /// all but those the CPU reads, a pass's WIDTH or HEIGHT.
    pub read_by_code: HashSet<String>,
}

/// An ISF's stages, parsed and adapted once, the variables they read
/// that they do not declare: the builtins (`TIME`, `DATE`...) its host
/// provides, and how its fragment stage reads each image.
pub(crate) struct ParsedStages {
    pub fragment: ast::TranslationUnit,
    pub vertex: Option<ast::TranslationUnit>,
    pub variables_read: HashSet<String>,
    /// The variables its vertex stage reads that it does not declare: none without one.
    pub read_by_the_vertex_stage: HashSet<String>,
    /// The images the fragment stage reads through their read functions
    /// (`shader_utils::rewrite_image_reads`), by ISF name, each a function of a position: its
    /// image INPUTS, in INPUTS order, then for a function of a position ([`Self::is_a_function`])
    /// its audio INPUTS, its IMPORTED images and its TARGET buffers. In a pass, its image INPUTS
    /// the vertex stage does not read.
    pub images_read_as_functions: Vec<String>,
    /// Those of [`Self::images_read_as_functions`] some read of which reads the image's own
    /// texture, which its read functions do not express (`textureGather`), or all of whose reads do,
    /// their sampler one the rewrite cannot follow (`shader_utils::ImageReads`): the texture bound
    /// to what is wired in, beside its read functions.
    pub images_reading_their_texture: Vec<String>,
}

impl ParsedStages {
    /// Applies the fixes that don't need the names of the images bound as textures (see
    /// `adapt_isf_glsl`), after rewriting the fragment stage's reads of its images: every image of
    /// a shader that can be a function ([`Self::is_a_function`]), else the image INPUTS of `isf`
    /// the vertex stage does not read. Why it cannot be a function is a diagnostic, not a
    /// warning: the pass renders it as its host does, and the user has nothing to change. See
    /// `343-ISF Captured Textures.md`.
    pub fn parse(isf: &isf::ParsedIsf, vertex: Option<&str>) -> Result<Self> {
        utils::debug_assert_off_ui_thread("parsing an ISF's GLSL");
        let Some(vertex) = vertex else {
            let fragment = parse_isf_glsl(isf.code, naga::ShaderStage::Fragment)?;
            // Varyings (both old `varying` and modern `in type name;` declarations) require a
            // vertex shader.
            if has_varying_declarations(&fragment) {
                return Err(user_error!(
                    "this ISF shader uses varying variables, but has no vertex shader"
                )
                .fix("add a vertex shader named after the .fs file, with the .vs extension, beside it, then update the scene"));
            }
            let inputs = |is_wanted: fn(&isf::InputType) -> bool| {
                (isf.header.INPUTS.iter())
                    .filter(move |input| is_wanted(&input.input_type))
                    .map(|input| input.NAME.clone())
            };
            let images = inputs(isf::InputType::is_image)
                .chain(inputs(isf::InputType::is_audio))
                .chain((isf.header.IMPORTED.iter()).flat_map(|imported| imported.keys().cloned()))
                .chain(
                    determine_passes(isf)
                        .into_iter()
                        .filter_map(|pass| pass.TARGET),
                );
            let mut rewritable: Vec<String> = Vec::new();
            for image in images {
                if !rewritable.contains(&image) {
                    rewritable.push(image);
                }
            }
            return Self::parse_rewriting(fragment, None, rewritable);
        };
        tracing::debug!(
            "an ISF renders an image instead of being a function: it has a vertex shader of its own"
        );
        let mut vertex = parse_isf_glsl(vertex, naga::ShaderStage::Vertex)?;
        adapt_isf_glsl(&mut vertex, naga::ShaderStage::Vertex)?;
        let read_by_the_vertex_stage = unshadowed_variables_read(&vertex);
        let rewritable: Vec<String> = (isf.header.INPUTS.iter())
            .filter(|input| input.input_type.is_image())
            .map(|input| input.NAME.clone())
            .filter(|name| !read_by_the_vertex_stage.contains(name))
            .collect();
        let fragment = parse_isf_glsl(isf.code, naga::ShaderStage::Fragment)?;
        Self::parse_rewriting(fragment, Some(vertex), rewritable)
    }

    /// The stages of an ISF, its fragment stage `fragment` and its vertex stage `vertex` parsed,
    /// the fragment stage's reads of the images `rewritable` rewritten into their read functions
    /// where they express them.
    fn parse_rewriting(
        mut fragment: ast::TranslationUnit,
        vertex: Option<ast::TranslationUnit>,
        rewritable: Vec<String>,
    ) -> Result<Self> {
        // Before the Y-flip and the `texture2D` rename of `adapt_isf_glsl`: a read rewritten keeps
        // the coordinates the shader wrote.
        expand_image_macros_into_reads(&mut fragment, &rewritable);
        // `ExcludesDeclaredNames`, as the macros it expanded read: `vec4 img = IMG_PIXEL(img, c)`
        // reads the image in its own initializer.
        let reads = rewrite_image_reads(
            &mut fragment,
            &rewritable,
            InitializerScope::ExcludesDeclaredNames,
        )?;
        let mut images_reading_their_texture = Vec::new();
        for (name, reads) in rewritable.iter().zip(reads) {
            match reads {
                ImageReads::Rewritten => {}
                ImageReads::ReadsItsTexture { reason } | ImageReads::Untraceable { reason } => {
                    tracing::debug!("an ISF reads the texture of '{name}': it is {reason}");
                    images_reading_their_texture.push(name.clone());
                }
            }
        }
        adapt_isf_glsl(&mut fragment, naga::ShaderStage::Fragment)?;
        let read_by_the_vertex_stage: HashSet<String> = vertex
            .as_ref()
            .map(unshadowed_variables_read)
            .unwrap_or_default();
        let variables_read = (unshadowed_variables_read(&fragment).into_iter())
            .chain(read_by_the_vertex_stage.iter().cloned())
            .collect();
        Ok(Self {
            fragment,
            vertex,
            variables_read,
            read_by_the_vertex_stage,
            images_read_as_functions: rewritable,
            images_reading_their_texture,
        })
    }

    /// Whether each of its passes is a function of a position, composed by its reader, its
    /// TARGET buffers baked, rather than a render pass (`function.rs`): it has no vertex shader of
    /// its own.
    pub fn is_a_function(&self) -> bool {
        self.vertex.is_none()
    }

    /// How the fragment stage reads `image`, one of [`Self::images_read_as_functions`], through
    /// `filter`.
    pub fn texture_read(&self, image: &str, filter: SamplerFilter) -> TextureRead {
        let reads_its_texture =
            (self.images_reading_their_texture.iter()).any(|read| read == image);
        isf_texture_read(image, filter, reads_its_texture)
    }

    /// Whether the fragment stage reads the image input `name` through its read functions,
    /// rather than as a texture.
    pub fn reads_image_as_function(&self, name: &str) -> bool {
        self.images_read_as_functions
            .iter()
            .any(|read| read == name)
    }

    /// Whether some image is read through its read functions.
    pub fn reads_some_image_as_function(&self) -> bool {
        !self.images_read_as_functions.is_empty()
    }
}

/// How an ISF's code reads `image` through `filter`: through its read functions, and where
/// `reads_its_texture` through its texture and sampler too, named as every GL-hosted shader names
/// them (`shader_utils::texture_binding_name`).
pub(super) fn isf_texture_read(
    image: &str,
    filter: SamplerFilter,
    reads_its_texture: bool,
) -> TextureRead {
    let access = if reads_its_texture {
        TextureAccess::ReadFunctionsAndTexture {
            texture: texture_binding_name(image),
            sampler: sampler_binding_name(image),
        }
    } else {
        TextureAccess::ReadFunctions
    };
    TextureRead::gl(image, filter, access)
}

/// The ISF code of the stage `stage`, parsed.
fn parse_isf_glsl(raw_code: &str, stage: naga::ShaderStage) -> Result<ast::TranslationUnit> {
    // PASSINDEX in a directive can't be resolved (we preprocess with it undefined),
    // so reject it early on the raw source, before parsing strips directives.
    verify_no_pass_index_in_directives(raw_code)?;
    ast::parse(raw_code).with_context(|| format!("In the {stage:?} shader"))
}

/// Applies only the fixes that don't need the names of the images bound as textures. The
/// image-call expansion and sampler aliasing of the images bound as textures run later, in
/// `ShaderCodeBuilder::build`, once their names are known.
fn adapt_isf_glsl(
    translation_unit: &mut ast::TranslationUnit,
    stage: naga::ShaderStage,
) -> Result<()> {
    // ISF shaders are OpenGL-style GLSL, with OpenGL's bottom-left Y origin
    // (`41-Sampler Alias and Inline Y-Flip.md`), from a fixed input set, so any bare `uniform` is
    // never fed; location 0 is reserved for the host's isf_FragNormCoord varying.
    apply_imported_glsl_fixes(translation_unit, stage, 1)?;
    // ISF-specific aliases: `vv_*` from v1 stay valid in v2 shaders that still ship
    // them, but naga doesn't know about that history. See `20-ISF Versions.md`.
    isf_v1_to_v2(translation_unit);
    Ok(())
}

/// We preprocess once with `PASSINDEX` undefined, so a directive branching on it would
/// silently resolve to the wrong pass. Must run on the raw source, before parsing strips
/// directives. See `79-GLSL AST.md`.
fn verify_no_pass_index_in_directives(code: &str) -> Result<()> {
    for line in code.lines() {
        let trimmed = line.trim_start();
        // `#if` also covers `#ifdef` and `#ifndef`.
        let is_conditional_directive = trimmed.starts_with("#if") || trimmed.starts_with("#elif");
        if is_conditional_directive && contains_keyword(trimmed, "PASSINDEX") {
            return Err(unsupported_error!(
                "this ISF shader branches on PASSINDEX inside a preprocessor directive"
            )
            .fix("branch at runtime instead: `if (PASSINDEX == ...)`"));
        }
    }
    Ok(())
}

pub(super) fn determine_passes(isf: &isf::ParsedIsf) -> Vec<isf::Pass> {
    let mut passes = match &isf.header.PASSES {
        Some(passes) if !passes.is_empty() => passes.clone(),
        _ => vec![isf::Pass::default()],
    };
    // WIDTH/HEIGHT only size named TARGET buffers; a pass without a TARGET
    // renders at the requested render size and its size expressions are ignored.
    // Matches both reference implementations (VVISF-GL and the JS
    // port). Stripping them here lets everything downstream (render-size
    // expressions, RENDERSIZE UBO fields, size-key dedup) treat such passes as
    // plain render-size passes.
    for pass in &mut passes {
        if pass.TARGET.is_none() {
            pass.WIDTH = None;
            pass.HEIGHT = None;
        }
    }
    passes
}

pub(super) struct NamedBuffer {
    pub name: String,
    /// The state keeping its last frame; `None` for a transient buffer.
    pub persistent_state: Option<StateSpec<DtyColorImage>>,
    /// Its size, as the last pass rendering into it says: what its persistent
    /// state keeps, and what the shader's size field reads.
    pub size: RenderSizeKey,
}

impl NamedBuffer {
    pub fn has_custom_size(&self) -> bool {
        has_custom_size(&self.size)
    }
}

/// A shared-group texture binding: the name it binds under in the shader and the
/// HirNode producing the image (a `HirParameterDyn` for an ISF INPUT, a `LoadImage` for
/// an IMPORTED image, a `HirStored` of the converted samples for audio). `add_pass_nodes`
/// turns each into a render-pass input pin + `Connection`, which converts it to
/// what `accepts` lists.
pub(super) struct SharedImageEntry {
    pub name: String,
    pub producer: OutputPin<TypedAtConstruction>,
    pub accepts: AcceptedEncodings,
}

/// The images every pass binds in the shared group, and the ISF's image
/// inputs among them, in INPUTS order: what a pass rendering in their join
/// joins; then the image inputs every pass reads through their read functions
/// (`shader_utils::rewrite_image_reads`), each with what is wired into it.
pub(super) struct SharedImages {
    pub entries: Vec<SharedImageEntry>,
    pub texture_inputs: Vec<OutputPin<TypedAtConstruction>>,
    pub function_reads: Vec<WiredRead>,
}

/// An image read through its read functions, and what is wired into it.
pub(super) type WiredRead = (TextureRead, OutputPin<TypedAtConstruction>);

/// A single value read through its stub, and what is wired into it.
pub(super) type WiredValueRead = (ValueRead, OutputPin<TypedAtConstruction>);

fn has_custom_size((width, height): &RenderSizeKey) -> bool {
    width.as_ref().is_some_and(|width| width.trim() != "$WIDTH")
        || height
            .as_ref()
            .is_some_and(|height| height.trim() != "$HEIGHT")
}

/// How the TARGET buffer `name` of `passes` stores what its passes render, as its host stores
/// one: in 32-bit floats where the first pass into it is FLOAT, else in 8 bits - a PERSISTENT
/// one too, as VVISF keeps it, so what accumulates over frames rounds off as it does there.
/// `None` when no pass renders into it.
pub(super) fn buffer_format(passes: &[isf::Pass], name: &str) -> Option<Format> {
    let first = (passes.iter()).find(|pass| pass.TARGET.as_deref() == Some(name))?;
    Some(match first.FLOAT {
        Some(true) => Format::F32,
        Some(false) | None => Format::UNORM8,
    })
}

/// What a pass renders into.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum PassTarget {
    /// A format the ISF fixes - a FLOAT pass's 32-bit floats, a buffer's ([`buffer_format`]), a
    /// generator's 8 bits, a filter reading a function's 16-bit floats - written in its host's
    /// convention (`shader_utils::gl_target_color`).
    Format(Format),
    /// The join of how its image inputs are stored (`slots::Stored::join`),
    /// known at runtime: a filter renders in what it reads, so a 16-bit or
    /// an overshooting image keeps its precision or its overshoot.
    JoinOfImageInputs,
}

/// What `pass` of `isf`, of `passes`, renders into: its TARGET buffer's format, else its
/// explicit format, else the join of the ISF's image inputs, or 8 bits for a generator, which
/// reads none. `reads_functions` when it reads an image input through its read functions
/// (`ParsedStages::reads_some_image_as_function`): what is wired there has no storage to join, and may
/// overshoot, so it renders in 16-bit floats.
pub(super) fn pass_target(
    isf: &isf::ParsedIsf,
    reads_functions: bool,
    passes: &[isf::Pass],
    pass: &isf::Pass,
) -> Option<PassTarget> {
    Some(match &pass.TARGET {
        Some(target) => PassTarget::Format(buffer_format(passes, target)?),
        None if pass.FLOAT == Some(true) => PassTarget::Format(Format::F32),
        None if reads_functions => PassTarget::Format(Format::F16),
        None if has_image_input(isf) => PassTarget::JoinOfImageInputs,
        None => PassTarget::Format(Format::UNORM8),
    })
}

/// What the last of `passes` renders into, which the ISF outputs ([`pass_target`]).
pub(super) fn output_target(
    isf: &isf::ParsedIsf,
    reads_functions: bool,
    passes: &[isf::Pass],
) -> Option<PassTarget> {
    pass_target(isf, reads_functions, passes, passes.last()?)
}

fn has_image_input(isf: &isf::ParsedIsf) -> bool {
    (isf.header.INPUTS.iter()).any(|input| input.input_type.is_image())
}

pub(super) fn collect_named_buffers(passes: &[isf::Pass]) -> Vec<NamedBuffer> {
    let mut named_buffers: Vec<NamedBuffer> = Vec::new();
    for pass in passes {
        if let Some(target) = &pass.TARGET {
            // A TARGET several passes render into is one buffer, of the format
            // its first pass says, of the size its last one does.
            if let Some(buffer) = named_buffers
                .iter_mut()
                .find(|buffer| buffer.name == *target)
            {
                buffer.size = render_size_key(pass);
                continue;
            }
            // ISF feedback is a history 1 step deep, read 1 step ago: what the
            // pass rendered last frame. It starts transparent, the expected ISF
            // cleared-buffer start.
            let persistent_state = (pass.PERSISTENT == Some(true)).then(|| {
                StateSpec::new(
                    StateId::named(target),
                    NonZeroUsize::MIN,
                    flat_color_initial(ColorValue::TRANSPARENT),
                )
            });
            named_buffers.push(NamedBuffer {
                name: target.clone(),
                persistent_state,
                size: render_size_key(pass),
            });
        }
    }
    named_buffers
}

/// The shader's declarations, but for the shared UBO's; the shared UBO's
/// fields fed by the builtins and the INPUTS; the images bound in the
/// shared group; and the single values its stages read through stubs.
fn build_shader_code(
    isf: &isf::ParsedIsf,
    stages: &ParsedStages,
    files: &BTreeMap<String, FileOnDisk>,
    named_buffers: &[NamedBuffer],
    parameters: &IsfParameters,
    graph: &mut HirGraph,
) -> Result<(
    ShaderCodeBuilder,
    GlslUniformBlock,
    SharedImages,
    Vec<WiredValueRead>,
)> {
    let mut code_builder = ShaderCodeBuilder::default();
    let mut uniform_block = GlslUniformBlock::new();
    let mut shared_image_entries = Vec::<SharedImageEntry>::new();

    uniform_block.add_builtins(&stages.variables_read, ISF_BUILTINS, &parameters.roles)?;
    let value_reads = add_pass_value_inputs(
        isf,
        stages,
        parameters,
        &mut code_builder,
        &mut uniform_block,
        graph,
    )?;

    let (texture_inputs, function_reads) = add_isf_image_inputs(
        isf,
        stages,
        &parameters.inputs,
        &mut code_builder,
        &mut shared_image_entries,
    )?;
    add_isf_audio_inputs(isf, &mut code_builder, &mut shared_image_entries, graph)?;
    add_imported_images(
        isf,
        files,
        &mut code_builder,
        &mut shared_image_entries,
        graph,
    )?;

    for buffer in named_buffers {
        code_builder.add_texture_2d(&buffer.name, PER_PASS_BIND_GROUP);
    }

    let shared_images = SharedImages {
        entries: shared_image_entries,
        texture_inputs,
        function_reads,
    };
    Ok((code_builder, uniform_block, shared_images, value_reads))
}

/// Appends the whole compiled ISF `isf`, with its `stages` and the `files`
/// its IMPORTED images name, into `graph` (UBOs, pipelines, one render pass
/// per PASS), returning the final pass's image, and what built degraded (a
/// pass reading a buffer no pass wrote yet this frame). `scene_name` labels
/// its passes. `parameters` feed each ISF input, by name (every
/// input of its `interface_of` needs one), and the roles it reads. Its
/// passes' shaders compile in parallel, each on a slice of `task`.
#[instrument(skip_all)]
pub(crate) async fn add_isf_nodes(
    task: &TaskContext,
    graph: &mut HirGraph,
    isf: &isf::ParsedIsf<'_>,
    stages: ParsedStages,
    files: &BTreeMap<String, FileOnDisk>,
    scene_name: &str,
    parameters: &IsfParameters,
) -> Result<(OutputPin<DtyColorImage>, Vec<Error>)> {
    let reads_functions = stages.reads_some_image_as_function();
    let passes = determine_passes(isf);
    let named_buffers = collect_named_buffers(&passes);
    // Which shared-UBO field each pass's RENDERSIZE reads (a compile-time fact),
    // plus the new output-size fields to add to the shared UBO.
    let render_size_fields = compute_render_size_fields(&passes);
    let output_render_size_field_names: Vec<String> = render_size_fields
        .output_fields
        .iter()
        .map(|(name, _)| name.clone())
        .collect();

    let (code_builder, mut uniform_block, shared_images, value_reads) =
        build_shader_code(isf, &stages, files, &named_buffers, parameters, graph)?;

    // The image-dependent passes (image-call expansion, sampler aliasing) run
    // in `ShaderCodeBuilder::build`, once the image names are known.
    let ParsedStages {
        fragment,
        vertex,
        read_by_the_vertex_stage,
        ..
    } = stages;
    let vertex =
        vertex.internal_context("only an ISF with a vertex shader of its own renders passes")?;
    let shader_code = code_builder.build(
        fragment,
        vertex,
        &read_by_the_vertex_stage,
        &uniform_block.declarations,
        &output_render_size_field_names,
    )?;

    let compiled_passes = Passes::of(
        &shader_code,
        passes.len(),
        &render_size_fields.per_pass_field,
    )
    .run_in_slices(task)
    .await?;

    let mut expansion = IsfExpansion::new(
        scene_name,
        isf,
        reads_functions,
        &passes,
        &shared_images,
        &parameters.inputs,
        parameters.roles.required(&InheritedRole::render_size())?,
        graph,
    )?;

    // Added after the render-size expressions: the shared UBO's size fields reuse them.
    expansion.add_size_fields(
        &mut uniform_block,
        &named_buffers,
        &render_size_fields.output_fields,
    )?;

    // TODO(ISF) debug option to print the graph and surface the output

    expansion.add_pass_nodes(compiled_passes, &named_buffers, uniform_block, value_reads)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passindex_in_directive_is_rejected() {
        // A directive branching on PASSINDEX would bake in the wrong pass - reject it.
        assert!(
            verify_no_pass_index_in_directives("#if PASSINDEX == 0\nvoid main() {}\n#endif")
                .is_err()
        );
    }

    #[test]
    fn passindex_in_runtime_if_is_allowed() {
        // The spec-compliant usage: PASSINDEX in a runtime `if`, not a directive.
        assert!(
            verify_no_pass_index_in_directives("void main() { if (PASSINDEX == 0) {} }").is_ok()
        );
    }

    #[test]
    #[expect(
        clippy::field_reassign_with_default,
        reason = "the test changes one field at a time between assertions"
    )]
    fn test_has_custom_size() {
        let mut pass = isf::Pass::default();
        pass.WIDTH = None;
        pass.HEIGHT = None;
        assert!(!has_custom_size(&render_size_key(&pass)));
        pass.WIDTH = Some("$WIDTH".into());
        pass.HEIGHT = None;
        assert!(!has_custom_size(&render_size_key(&pass)));
        pass.WIDTH = Some("$HEIGHT".into());
        pass.HEIGHT = None;
        assert!(has_custom_size(&render_size_key(&pass)));
        pass.WIDTH = Some("$WIDTH*2".into());
        pass.HEIGHT = None;
        assert!(has_custom_size(&render_size_key(&pass)));
    }
}
