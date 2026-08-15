use crate::data_graph::{DataNode, *};
use crate::ir::*;
use crate::pin::*;
use crate::shader_interface::{
    BindGroupLayouts, ShaderInterface, StorageTextureBinding, reflect_compute_workgroup_size,
};
use runtime::operations::prelude::{
    DataType, DtyFloat, DtyImageSize, DtyUint, RoundingMode, ShaderStage,
};
use runtime::operations::wgpu;
use utils::Result;

/// A whole compute dispatch from just a compute shader, as a composite node: a
/// blackbox with named, typed pins that appends its IR nodes into the caller's
/// graph (`expand_into`). `new` reflects the shader's entire bind-group
/// interface - one flat, name-addressed pin per read-only entry (a texture, a
/// sampler, an individual uniform-buffer field), reached through the inherited
/// `DataNode::input_pin(name)` - plus one **output** image per
/// `texture_storage_2d` it writes, named after the binding:
///
/// ```ignore
/// let mut pass = DtnAllInOneComputePass::new(COMPUTE_WGSL)?;
/// pass.output_size.connect(render_size);
/// pass.invocation_count_x.connect(width);
/// pass.set_invocation_count_y(height);
/// pass.input_pin("t_source")?.connect(image)?;
/// let written = graph.add_node(pass)?.output_pin_named("output_tex")?;
/// ```
///
/// The pass allocates the textures it writes, so it cannot accumulate into an
/// existing image and only `write` storage textures are accepted. See
/// `154-Compute Storage Outputs.md`.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnAllInOneComputePass {
    pub label: Option<String>,
    /// The size of every storage texture this pass allocates.
    // TODO(Compiler) one size for all of them is a placeholder - a shader writing
    // several storage textures may well want them at different sizes (a reduction
    // writing a full-size result and a 1x1 summary). The atomic already carries a
    // size pin per `StorageOutputSlot`; only this composite collapses them, so
    // lifting it is a pin-per-output change here and nothing downstream.
    pub output_size: InputPin<DtyImageSize>,
    /// How many shader invocations to run, *not* how many workgroups - those are
    /// derived by dividing by the reflected `@workgroup_size`. `x` is required;
    /// an absent `y` or `z` means 1.
    pub invocation_count_x: InputPin<DtyUint>,
    pub(crate) invocation_count_y: Option<InputPin<DtyUint>>,
    pub(crate) invocation_count_z: Option<InputPin<DtyUint>>,
    /// One flat, name-addressed pin per read-only shader entry, built by `new`
    /// from the reflected interface - callers go through the inherited
    /// `input_pin(name)`. Storage textures are absent: they are outputs.
    pub(crate) inputs: Vec<InputPin<TypedAtConstruction>>,
    compute_wgsl: String,
    workgroup_size: [u32; 3],
    interface: ShaderInterface,
}

impl DtnAllInOneComputePass {
    /// Reflects `compute_wgsl`'s whole bind-group interface: read-only bindings
    /// become named input pins (typed like `DtnAllInOneFullscreenPass`'s), and
    /// each `texture_storage_2d` becomes an output image named after it. Errs on
    /// a duplicate input name, a shader with no single `@compute` entry point, a
    /// non-`write` storage texture, or a group mixing storage and non-storage
    /// bindings.
    pub fn new(compute_wgsl: &str) -> Result<Self> {
        let module = naga::front::wgsl::parse_str(compute_wgsl)
            .map_err(|error| format!("the compute shader does not compile: {error}"))?;
        let workgroup_size = reflect_compute_workgroup_size(&module)?;
        let (interface, inputs) = ShaderInterface::reflect(
            &[(&module, wgpu::ShaderStages::COMPUTE)],
            Self::DECLARED_PIN_NAMES,
        )?;

        Ok(dtn_all_in_one_compute_pass_with_pins!({
            label: None,
            inputs,
            compute_wgsl: compute_wgsl.to_owned(),
            workgroup_size,
            interface,
        }))
    }

    /// Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        self.interface
            .storage_textures()
            .iter()
            .map(|storage_texture| {
                OutputPinSpec::new(storage_texture.name.clone(), DataType::Image)
            })
            .collect()
    }
}

impl TypedDataNode for DtnAllInOneComputePass {
    type Outputs = Result<OutputPins>;
    /// Returns one image per storage texture the shader writes.
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPins> {
        let label_prefix = self.label.as_deref().unwrap_or("Compute Pass").to_owned();

        let (mut layouts, bind_groups, storage_textures) =
            self.interface
                .add_to_graph(graph, self.inputs, &label_prefix)?;

        let pipeline = {
            let mut pipeline = DtnComputePipeline::new();
            pipeline.label = Some(label_prefix.clone());
            pipeline
                .compute_shader
                .connect(graph.add_node(DtnShaderModule::wgsl(
                    self.compute_wgsl,
                    ShaderStage::Compute,
                )));
            layouts.connect_to_compute_pipeline(&mut pipeline);
            graph.add_node(pipeline)
        };

        let compute_pass = {
            let mut pass = DtnComputePass::new();
            pass.label = self.label;
            pass.pipeline.connect(pipeline);
            for (group_index, bind_group) in bind_groups {
                pass.add_bind_group(group_index, bind_group);
            }
            add_storage_outputs(
                &mut pass,
                &mut layouts,
                &storage_textures,
                required(&self.output_size)?,
            )?;

            let count_x = workgroup_count_for(
                graph,
                required(&self.invocation_count_x)?,
                self.workgroup_size[0],
            )?;
            pass.workgroup_count_x.connect(count_x);
            // Absent = one invocation = one workgroup, so no nodes at all.
            if let Some(pin) = &self.invocation_count_y {
                let count = workgroup_count_for(graph, required(pin)?, self.workgroup_size[1])?;
                pass.set_workgroup_count_y(count);
            }
            if let Some(pin) = &self.invocation_count_z {
                let count = workgroup_count_for(graph, required(pin)?, self.workgroup_size[2])?;
                pass.set_workgroup_count_z(count);
            }
            graph.add_node(pass)
        };
        Ok(compute_pass)
    }
}

/// One storage output per reflected storage texture, all sized by `output_size`,
/// plus the layout of each group they land in - `add_to_graph` deliberately left
/// those groups unbuilt, since the pass owns the textures it writes.
fn add_storage_outputs(
    pass: &mut DtnComputePass,
    layouts: &mut BindGroupLayouts,
    storage_textures: &[StorageTextureBinding],
    output_size: OutputPin<DtyImageSize>,
) -> Result<()> {
    for storage_texture in storage_textures {
        pass.add_storage_output(
            storage_texture.name.clone(),
            StorageOutput {
                group_index: storage_texture.group_index,
                binding: storage_texture.binding,
                format: storage_texture.format,
            },
            output_size,
        );
    }
    pass.connect_storage_group_layouts(|group_index| {
        layouts
            .delegate_group_to_caller(group_index)
            .ok_or_else(|| {
                format!("the shader declares no bindings in group {group_index} (compiler bug)")
                    .into()
            })
    })
}

/// A pin must be connected before the node is inserted - for an `Option` pin,
/// absence is spelled `None`, so an unplugged one is a forgotten connection.
fn required<K: StaticPinKind>(pin: &InputPin<K>) -> Result<OutputPin<K>> {
    pin.producer().ok_or_else(|| {
        format!(
            "the '{}' pin is unplugged - connect it before expand_into",
            pin.name
        )
        .into()
    })
}

/// `ceil(invocations / workgroup_size)`, as graph nodes.
///
/// **Exact for up to 2^24 invocations, and wrong above that** - f32 cannot
/// represent every integer past 2^24, so `2^24 + 1` rounds down to `2^24` before
/// the division and the result is one workgroup short, silently leaving the tail
/// unwritten. Below that it never rounds the wrong way: an exact multiple lands
/// exactly on its integer (IEEE division is correctly rounded and the quotient is
/// representable) and a non-multiple stays at least `1/workgroup_size` away from
/// one. That ceiling is *just* out of reach at wgpu's default
/// `max_compute_workgroups_per_dimension` of 65535 - 65535 * 256 is 256 short of
/// 2^24 - but we request `adapter.limits()`, and drivers commonly report far more
/// workgroups in X, so it is not unreachable by construction.
// TODO(Compiler) do this in integer arithmetic once we have integer math nodes,
// which removes the 2^24 ceiling entirely; `DtnMathExpression` is float-only
// today. Only reachable with a >16.7M-invocation 1D dispatch, which needs storage
// buffers we don't have yet. See [[Integer Math Nodes]].
fn workgroup_count_for(
    graph: &mut IrGraph,
    invocations: OutputPin<DtyUint>,
    workgroup_size: u32,
) -> Result<OutputPin<DtyUint>> {
    if workgroup_size == 1 {
        return Ok(invocations); // One invocation per workgroup - nothing to divide.
    }
    let as_float = {
        let mut convert = DtnConvertTo::<DtyFloat>::new_from(DataType::Uint);
        convert.input.connect(invocations)?;
        graph.add_node(convert)
    };
    let divided = {
        let mut math = DtnMathExpression::new(format!("$invocations / {workgroup_size}."));
        math.input_pin("invocations")?.connect(as_float)?;
        graph.add_node(math)
    };
    let mut rounded = DtnConvertFloatToUint::new(RoundingMode::Ceil);
    rounded.float.connect(divided);
    Ok(graph.add_node(rounded))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::DtnLoadImage;
    use runtime::operations::prelude::{MipmapMode, SamplerFilter};
    use values::prelude::{FloatValue, PathValue, UintValue};

    const COMPUTE_WITH_EVERYTHING: &str = r"
struct Params { brightness: f32 };
@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var t_source: texture_2d<f32>;
@group(0) @binding(2) var s_source: sampler;
@group(1) @binding(0) var output_tex: texture_storage_2d<rgba8unorm, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let uv = vec2f(f32(id.x), f32(id.y)) / 64.;
    let sampled = textureSampleLevel(t_source, s_source, uv, 0.) * params.brightness;
    textureStore(output_tex, vec2i(id.xy), sampled);
}
";

    /// The read-only half of the interface flattens to name-addressed pins just
    /// like a fullscreen pass; the storage texture is *not* among them - the pass
    /// allocates it, so it is an output.
    #[test]
    fn storage_textures_are_outputs_and_the_rest_are_pins() {
        let pass = DtnAllInOneComputePass::new(COMPUTE_WITH_EVERYTHING).unwrap();
        let inputs: Vec<(&str, DataType)> = pass
            .input_pins()
            .iter()
            .map(|pin| (pin.name(), pin.data_type()))
            .collect();
        assert_eq!(
            inputs,
            vec![
                ("output_size", DataType::ImageSize),
                ("invocation_count_x", DataType::Uint),
                ("brightness", DataType::Float),
                ("t_source", DataType::Image),
                ("s_source", DataType::Sampler),
            ]
        );
        let outputs: Vec<(String, DataType)> = pass
            .output_pin_specs()
            .into_iter()
            .map(|spec| (spec.name, spec.data_type))
            .collect();
        assert_eq!(outputs, vec![("output_tex".to_owned(), DataType::Image)]);
    }

    /// The pass builds the whole group holding its storage textures, so it can't
    /// share that group with bindings it knows nothing about.
    #[test]
    fn a_group_mixing_storage_and_other_bindings_errs() {
        assert!(
            DtnAllInOneComputePass::new(
                r"
@group(0) @binding(0) var t_source: texture_2d<f32>;
@group(0) @binding(1) var output_tex: texture_storage_2d<rgba8unorm, write>;

@compute @workgroup_size(1)
fn main() { textureStore(output_tex, vec2i(0), textureLoad(t_source, vec2i(0), 0)); }
"
            )
            .is_err()
        );
    }

    /// The whole path end-to-end: reflected pins reach their bind groups, the
    /// storage group is delegated to the pass, and the result codegens.
    #[test]
    fn a_wired_pass_builds_a_graph_that_codegens() {
        let mut graph = IrGraph::new();
        let render_size = graph.add_node(DtnRenderSize);

        let image = {
            let mut load = DtnLoadImage::new();
            load.path
                .connect(graph.add_node(DtnConstant::new(PathValue::new("dummy.png"))));
            graph.add_node(load).unwrap()
        };
        let sampler = {
            let mut sampler = DtnSampler::new();
            let linear = graph.add_node(DtnConstant::new(SamplerFilter::Linear));
            sampler.magnification.connect(linear);
            sampler.minification.connect(linear);
            sampler
                .mipmap_mode
                .connect(graph.add_node(DtnConstant::new(MipmapMode::Off)));
            graph.add_node(sampler)
        };

        let compute_pass = {
            let mut pass = DtnAllInOneComputePass::new(COMPUTE_WITH_EVERYTHING).unwrap();
            pass.output_size.connect(render_size);
            let count = graph.add_node(DtnConstant::new(UintValue(64)));
            pass.invocation_count_x.connect(count);
            pass.set_invocation_count_y(count);
            pass.input_pin("t_source").unwrap().connect(image).unwrap();
            pass.input_pin("s_source")
                .unwrap()
                .connect(sampler)
                .unwrap();
            pass.input_pin("brightness")
                .unwrap()
                .connect(graph.add_node(DtnConstant::new(FloatValue(0.5))))
                .unwrap();
            graph.add_node(pass).unwrap()
        };
        graph.set_output(compute_pass.output_pin_named("output_tex").unwrap());

        assert!(codegen(&graph).is_ok());
    }

    /// Unplugged is always an error, never "use a default".
    #[test]
    fn an_unplugged_required_pin_errs() {
        for connect_size in [false, true] {
            let mut graph = IrGraph::new();
            let mut pass = DtnAllInOneComputePass::new(COMPUTE_WITH_EVERYTHING).unwrap();
            if connect_size {
                pass.output_size.connect(graph.add_node(DtnRenderSize));
            } else {
                pass.invocation_count_x
                    .connect(graph.add_node(DtnConstant::new(UintValue(64))));
            }
            assert!(graph.add_node(pass).is_err());
        }
    }

    /// The arithmetic `workgroup_count_for` builds as graph nodes: an `f32`
    /// division followed by `RoundingMode::Ceil` (`OpConvertFloatToUint`). This
    /// pins the *numeric* claim in that function's doc comment across the
    /// thresholds where an off-by-one would hide, up to and including the 2^24
    /// ceiling where f32 stops representing every integer. The wiring itself is
    /// what the snapshot tests cover.
    /// What `workgroup_count_for`'s three nodes compute between them:
    /// `DtnConvertTo::<DtyFloat>` then `DtnMathExpression`'s division then
    /// `DtnConvertFloatToUint(Ceil)` (whose `float_as_uint` is `ceil().max(0.)`).
    fn as_the_graph_computes_it(invocations: u32, workgroup_size: u32) -> u32 {
        if workgroup_size == 1 {
            return invocations; // The short-circuit, exact for every u32.
        }
        (invocations as f32 / workgroup_size as f32).ceil().max(0.) as u32
    }

    #[test]
    fn the_workgroup_count_never_under_or_over_dispatches() {
        let magnitudes = [
            512u32,
            1080,
            1920,
            3840,
            4096,
            8192,
            16_384,
            1 << 20,
            // The exact ceiling of the f32 path, and the most invocations wgpu's
            // default `max_compute_workgroups_per_dimension` can ask for
            // (65535 * 256, which is 256 short of it).
            65535 * 256,
            1 << 24,
        ];
        for workgroup_size in 1..=64u32 {
            let counts = (0..=256).chain(magnitudes.iter().flat_map(|magnitude| {
                let exact = magnitude - magnitude % workgroup_size;
                [exact - 1, exact, exact + 1, *magnitude]
            }));
            // Above the f32 ceiling the formula is knowingly wrong; that cliff
            // is pinned by `above_the_f32_ceiling_it_under_dispatches` instead.
            for invocations in counts.filter(|n| *n <= (1 << 24)) {
                let count = as_the_graph_computes_it(invocations, workgroup_size);
                assert!(
                    count * workgroup_size >= invocations,
                    "{invocations} invocations in workgroups of {workgroup_size} under-dispatched to {count}"
                );
                assert!(
                    invocations == 0 || (count - 1) * workgroup_size < invocations,
                    "{invocations} invocations in workgroups of {workgroup_size} over-dispatched to {count}"
                );
            }
        }
    }

    /// The known limitation, pinned so it can't drift or be forgotten: one past
    /// 2^24 an f32 can no longer represent every integer, the invocation count
    /// rounds *down* before the division, and the dispatch comes up a whole
    /// workgroup short - silently leaving the tail unwritten. Unreachable today
    /// (it needs a >16.7M-invocation 1D dispatch, so storage buffers we don't
    /// have), and removed by integer math nodes - at which point this test starts
    /// failing, which is the reminder to delete it.
    #[test]
    fn above_the_f32_ceiling_it_under_dispatches() {
        let invocations = (1 << 24) + 1;
        assert_eq!(as_the_graph_computes_it(invocations, 2), 1 << 23);
        assert_eq!(invocations.div_ceil(2), (1 << 23) + 1); // what it should be
        // One below the ceiling everything is still exact.
        assert_eq!(as_the_graph_computes_it((1 << 24) - 1, 2), (1 << 23));
        assert_eq!(((1u32 << 24) - 1).div_ceil(2), 1 << 23);
    }
}
