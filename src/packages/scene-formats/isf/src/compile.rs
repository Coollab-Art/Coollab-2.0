//! ISF compilation orchestrator: an ISF's pins read from its header
//! ([`signature_of`]), and its shader source (+ optional vertex shader) driven
//! through the stages declared below into a graph ([`add_isf_nodes`]).

use super::glsl_transforms::isf_v1_to_v2;
use super::inputs::{
    add_builtin_isf_uniforms, add_imported_images, add_isf_audio_inputs, add_isf_image_inputs,
    add_isf_variable_inputs, input_pin_of_isf_input,
};
use super::parse as isf;
use super::pass_nodes::{IsfExpansion, RenderSizeFields, compute_render_size_fields};
use super::pass_shaders::{CompiledPasses, Passes, ShaderCompile};
use super::shader_code::ShaderCodeBuilder;
use compiler::image::flat_color_initial;
use compiler::ir::*;
use compiler::pin::*;
use compiler::{GlslUniformBlock, Signature};
use glsl_utils::{
    ForeignGlslFixes, VaryingRewrite, apply_foreign_glsl_fixes, ast, has_varying_declarations,
};
use runtime::operations::prelude::*;
use runtime::operations::wgpu;
use scene_format::FileOnDisk;
use std::collections::{BTreeMap, HashMap};
use std::num::NonZeroUsize;
use tasks::TaskContext;
use tracing::instrument;
use utils::{Error, Result, ResultExt, contains_keyword, unsupported_error, user_error};
use values::prelude::ColorValue;

/// Bind group index for the shared group (the single UBO + input images/audio).
pub(super) const SHARED_BIND_GROUP: u32 = 0;
/// Bind group index for the per-pass group (named buffer textures only - no UBO).
pub(super) const PER_PASS_BIND_GROUP: u32 = 1;

// The per-image GLSL names this codegen authors - the single source of the
// convention. The resource tables (`pass_nodes`) and the macro expansion
// (`glsl_transforms`) must produce these exact identifiers.
pub(super) fn texture_binding_name(image: &str) -> String {
    format!("{image}CoollabTexture")
}
pub(super) fn sampler_binding_name(image: &str) -> String {
    format!("{image}CoollabSampler")
}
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

/// One pin per ISF input, named after it, in INPUTS order.
pub(crate) fn signature_of(isf: &isf::ParsedIsf) -> Result<Signature> {
    let inputs = isf
        .header
        .INPUTS
        .iter()
        .filter_map(|input| input_pin_of_isf_input(input).transpose())
        .collect::<Result<Vec<_>>>()?;
    Ok(Signature {
        inputs,
        output: OutputPinSpec::new("image", DataType::Image),
    })
}

/// Applies only the fixes that don't need the image names. The image-call expansion
/// and sampler aliasing run later, in `ShaderCodeBuilder::build`, once the image names
/// are known.
fn parse_and_adapt_isf_glsl(
    raw_code: &str,
    stage: naga::ShaderStage,
) -> Result<ast::TranslationUnit> {
    // PASSINDEX in a directive can't be resolved (we preprocess with it undefined),
    // so reject it early on the raw source, before parsing strips directives.
    verify_no_pass_index_in_directives(raw_code)?;

    let mut translation_unit =
        ast::parse(raw_code).with_context(|| format!("In the {stage:?} shader"))?;

    apply_foreign_glsl_fixes(
        &mut translation_unit,
        stage,
        ForeignGlslFixes {
            // ISF shaders are OpenGL-style GLSL.
            opengl_to_vulkan: true,
            // location 0 is reserved for the host's isf_FragNormCoord varying.
            rewrite_varyings: VaryingRewrite::FromLocation(1),
            // ISF has a fixed input set, so any bare `uniform` is never fed -> zero it.
            strip_unknown_uniforms: true,
            // ISF shaders use OpenGL's bottom-left Y origin. See `41-Sampler Alias and Inline Y-Flip.md`.
            flip_y: true,
        },
    )?;
    // ISF-specific aliases: `vv_*` from v1 stay valid in v2 shaders that still ship
    // them, but naga doesn't know about that history. See `20-ISF Versions.md`.
    isf_v1_to_v2(&mut translation_unit);
    Ok(translation_unit)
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

fn determine_passes(isf: &isf::ParsedIsf) -> Vec<isf::Pass> {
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
    pub format: wgpu::TextureFormat,
    /// The state keeping its last frame; `None` for a transient buffer.
    pub persistent_state: Option<StateSpec<DtyImage>>,
    pub has_custom_size: bool,
}

/// A shared-group texture binding: the name it binds under in the shader and the
/// node producing the image (a `GraphInput` for an ISF INPUT, a `LoadImage` for
/// an IMPORTED image, a `MultiChannelBufferToImage` for audio). `create_pass_nodes`
/// turns each into a render-pass input pin + `Connection`.
pub(super) struct SharedImageEntry {
    pub name: String,
    pub producer: OutputPin<DtyImage>,
}

fn has_custom_size(pass: &isf::Pass) -> bool {
    pass.WIDTH
        .as_ref()
        .is_some_and(|width| width.trim() != "$WIDTH")
        || pass
            .HEIGHT
            .as_ref()
            .is_some_and(|height| height.trim() != "$HEIGHT")
}

pub(super) fn pass_output_format(pass: &isf::Pass) -> wgpu::TextureFormat {
    if pass.FLOAT == Some(true) {
        wgpu::TextureFormat::Rgba32Float
    } else if pass.PERSISTENT == Some(true) {
        // Persistent buffers accumulate values across frames, so they need higher
        // precision to avoid rounding errors (e.g. trails that never fully fade).
        wgpu::TextureFormat::Rgba16Float
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    }
}

fn collect_named_buffers(passes: &[isf::Pass]) -> Vec<NamedBuffer> {
    let mut named_buffers: Vec<NamedBuffer> = Vec::new();
    for pass in passes {
        if let Some(target) = &pass.TARGET {
            // A TARGET several passes render into is one buffer, as its first
            // pass describes it.
            if named_buffers.iter().any(|buffer| buffer.name == *target) {
                continue;
            }
            let format = pass_output_format(pass);
            // ISF feedback is ping-pong: the buffer only ever reads 1 frame ago,
            // and starts transparent, the expected ISF cleared-buffer start.
            let persistent_state = (pass.PERSISTENT == Some(true)).then(|| {
                StateSpec::new(
                    StateId::named(target),
                    NonZeroUsize::MIN,
                    flat_color_initial(ColorValue::TRANSPARENT),
                )
            });
            named_buffers.push(NamedBuffer {
                name: target.clone(),
                format,
                persistent_state,
                has_custom_size: has_custom_size(pass),
            });
        }
    }
    named_buffers
}

/// The shader's declarations, but for the shared UBO's; the shared UBO's
/// fields fed by the builtins and the INPUTS; and the images bound in the
/// shared group.
fn build_shader_code(
    isf: &isf::ParsedIsf,
    combined_code: &str,
    files: &BTreeMap<String, FileOnDisk>,
    named_buffers: &[NamedBuffer],
    input_producers: &HashMap<String, OutputPin<TypedAtConstruction>>,
    graph: &mut IrGraph,
    id_scope: &str,
) -> Result<(ShaderCodeBuilder, GlslUniformBlock, Vec<SharedImageEntry>)> {
    let mut code_builder = ShaderCodeBuilder::default();
    let mut uniform_block = GlslUniformBlock::new();
    let mut shared_image_entries = Vec::<SharedImageEntry>::new();

    add_builtin_isf_uniforms(combined_code, id_scope, &mut uniform_block, graph)?;
    add_isf_variable_inputs(
        isf,
        input_producers,
        &mut code_builder,
        &mut uniform_block,
        graph,
    )?;

    add_isf_image_inputs(
        isf,
        input_producers,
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

    Ok((code_builder, uniform_block, shared_image_entries))
}

/// Appends the whole compiled ISF `isf`, with its `vertex` shader and the
/// `files` its IMPORTED images name, into `graph` (UBOs, pipelines, one render
/// pass per PASS), returning the final pass's image, and what compiled
/// degraded (a pass reading a buffer no pass wrote yet this frame). `id_scope`
/// scopes the variable ids it declares. `input_producers` feeds each ISF
/// input, by name: every input of its [`signature_of`] needs one.
///
/// Its passes' shaders compile one after the other, on this thread: for an
/// ISF a node generates, which expands within a compile already running.
#[instrument(level = "debug", skip_all)]
pub(crate) fn add_isf_nodes(
    graph: &mut IrGraph,
    isf: &isf::ParsedIsf,
    vertex: Option<&str>,
    files: &BTreeMap<String, FileOnDisk>,
    id_scope: &str,
    input_producers: &HashMap<String, OutputPin<TypedAtConstruction>>,
) -> Result<(OutputPin<DtyImage>, Vec<Error>)> {
    let (prepared, compiles) =
        prepare_isf_nodes(graph, isf, vertex, files, id_scope, input_producers)?;
    prepared.finish(graph, compiles.run_here()?, id_scope, input_producers)
}

/// [`add_isf_nodes`], its passes' shaders compiled in parallel, each on a
/// slice of `task`.
#[instrument(level = "debug", skip_all)]
pub(crate) async fn add_isf_nodes_in_slices(
    task: &TaskContext,
    graph: &mut IrGraph,
    isf: &isf::ParsedIsf<'_>,
    vertex: Option<&str>,
    files: &BTreeMap<String, FileOnDisk>,
    id_scope: &str,
    input_producers: &HashMap<String, OutputPin<TypedAtConstruction>>,
) -> Result<(OutputPin<DtyImage>, Vec<Error>)> {
    let (prepared, compiles) =
        prepare_isf_nodes(graph, isf, vertex, files, id_scope, input_producers)?;
    let compiled = compiles.run_in_slices(task).await?;
    prepared.finish(graph, compiled, id_scope, input_producers)
}

/// What [`add_isf_nodes`] adds before its passes' shaders compile, and what
/// it adds once they have.
struct PreparedIsf {
    passes: Vec<isf::Pass>,
    named_buffers: Vec<NamedBuffer>,
    render_size_fields: RenderSizeFields,
    uniform_block: GlslUniformBlock,
    shared_image_entries: Vec<SharedImageEntry>,
    vertex_count: u32,
}

/// Everything [`add_isf_nodes`] does up to its passes' shaders, and their
/// compiles.
fn prepare_isf_nodes(
    graph: &mut IrGraph,
    isf: &isf::ParsedIsf,
    vertex: Option<&str>,
    files: &BTreeMap<String, FileOnDisk>,
    id_scope: &str,
    input_producers: &HashMap<String, OutputPin<TypedAtConstruction>>,
) -> Result<(PreparedIsf, Passes<ShaderCompile>)> {
    // Parse each stage once and apply the foreign-GLSL fixes + ISF v1->v2 aliases. The
    // image-dependent passes (image-call expansion, sampler aliasing) run later in
    // `ShaderCodeBuilder::build`, once the image names are known.
    let fragment_unit = parse_and_adapt_isf_glsl(isf.code, naga::ShaderStage::Fragment)?;
    let custom_vertex_unit = vertex
        .map(|code| parse_and_adapt_isf_glsl(code, naga::ShaderStage::Vertex))
        .transpose()?;

    // Varyings (both old `varying` and modern `in type name;` declarations) require a vertex shader.
    if custom_vertex_unit.is_none() && has_varying_declarations(&fragment_unit) {
        return Err(user_error!(
            "this ISF shader uses varying variables, but has no vertex shader"
        )
        .fix("add a vertex shader named after the .fs file, with the .vs extension, beside it, then update the scene"));
    }

    // Preprocessed, comment-free source used only for keyword detection (TIME,
    // FRAMEINDEX, ...); the actual transforms run on the ASTs above.
    let combined_code = {
        let mut code = ast::emit(&fragment_unit);
        if let Some(vertex_unit) = &custom_vertex_unit {
            code.push('\n');
            code.push_str(&ast::emit(vertex_unit));
        }
        code
    };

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

    let (code_builder, uniform_block, shared_image_entries) = build_shader_code(
        isf,
        &combined_code,
        files,
        &named_buffers,
        input_producers,
        graph,
        id_scope,
    )?;

    let shader_code = code_builder.build(
        fragment_unit,
        custom_vertex_unit,
        &uniform_block.declarations,
        &output_render_size_field_names,
    )?;

    let compiles = Passes::of(
        &shader_code,
        passes.len(),
        &render_size_fields.per_pass_field,
    );
    let prepared = PreparedIsf {
        passes,
        named_buffers,
        render_size_fields,
        uniform_block,
        shared_image_entries,
        vertex_count: shader_code.vertex_count,
    };
    Ok((prepared, compiles))
}

impl PreparedIsf {
    fn finish(
        self,
        graph: &mut IrGraph,
        compiled_passes: CompiledPasses,
        id_scope: &str,
        input_producers: &HashMap<String, OutputPin<TypedAtConstruction>>,
    ) -> Result<(OutputPin<DtyImage>, Vec<Error>)> {
        let mut expansion = IsfExpansion::new(
            id_scope,
            &self.passes,
            &self.shared_image_entries,
            input_producers,
            graph,
        )?;

        // Built after the render-size expressions: the shared UBO's size fields reuse them.
        let shared_ubo = expansion.add_shared_ubo(
            self.uniform_block.producers,
            &self.render_size_fields.output_fields,
            // All passes compile from the same fragment source (only the PASSINDEX and
            // RENDERSIZE defines vary, and neither can alter declarations), so pass 0's
            // module serves for reflecting the UBO block's layout.
            &compiled_passes.fragment[0],
        )?;

        // TODO(ISF) debug option to print the graph and surface the output

        expansion.add_pass_nodes(
            compiled_passes,
            self.vertex_count,
            &self.named_buffers,
            shared_ubo,
        )
    }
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
        assert!(!has_custom_size(&pass));
        pass.WIDTH = Some("$WIDTH".into());
        pass.HEIGHT = None;
        assert!(!has_custom_size(&pass));
        pass.WIDTH = Some("$HEIGHT".into());
        pass.HEIGHT = None;
        assert!(has_custom_size(&pass));
        pass.WIDTH = Some("$WIDTH*2".into());
        pass.HEIGHT = None;
        assert!(has_custom_size(&pass));
    }
}
