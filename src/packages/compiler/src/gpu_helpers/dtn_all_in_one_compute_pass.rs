use crate::data_graph::{DataNode, *};
use crate::ir::*;
use crate::pin::*;
use crate::shader_interface::{
    ShaderInterface, StorageTextureBinding, reflect_compute_workgroup_size,
};
use runtime::operations::prelude::{
    DataType, DtyFloat, DtyImageSize, DtyInt, RoundingMode, ShaderStage,
};
use runtime::operations::wgpu;
use utils::Result;
use utils::ResultExt;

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
    pub invocation_count_x: InputPin<DtyInt>,
    pub(crate) invocation_count_y: Option<InputPin<DtyInt>>,
    pub(crate) invocation_count_z: Option<InputPin<DtyInt>>,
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
    /// become named input pins (typed like `DtnFullscreenPass`'s), and
    /// each `texture_storage_2d` becomes an output image named after it. Errs on
    /// a duplicate input name, a shader with no single `@compute` entry point, a
    /// non-`write` storage texture, or a group mixing storage and non-storage
    /// bindings.
    pub fn new(compute_wgsl: &str) -> Result<Self> {
        let module = naga::front::wgsl::parse_str(compute_wgsl)
            .context("the compute shader does not compile")?;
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

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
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

        let (layouts, bindings, storage_textures) =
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
            for binding in bindings {
                binding.add_to_compute_pass(&mut pass);
            }
            add_storage_outputs(
                &mut pass,
                &storage_textures,
                self.output_size.require_producer()?,
            );

            let count_x = workgroup_count_for(
                graph,
                self.invocation_count_x.require_producer()?,
                self.workgroup_size[0],
            )?;
            pass.workgroup_count_x.connect(count_x);
            // Absent = one invocation = one workgroup, so no nodes at all.
            if let Some(pin) = &self.invocation_count_y {
                let count =
                    workgroup_count_for(graph, pin.require_producer()?, self.workgroup_size[1])?;
                pass.set_workgroup_count_y(count);
            }
            if let Some(pin) = &self.invocation_count_z {
                let count =
                    workgroup_count_for(graph, pin.require_producer()?, self.workgroup_size[2])?;
                pass.set_workgroup_count_z(count);
            }
            graph.add_node(pass)
        };
        Ok(compute_pass)
    }
}

/// One storage output per reflected storage texture, all sized by `output_size`.
fn add_storage_outputs(
    pass: &mut DtnComputePass,
    storage_textures: &[StorageTextureBinding],
    output_size: OutputPin<DtyImageSize>,
) {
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
}

/// `ceil(invocations / workgroup_size)`, as graph nodes.
///
/// Exact for every `u32` invocation count: `DtnMathExpression` computes in
/// `f64`, which represents every integer up to 2^53, and IEEE division is
/// correctly rounded, so an exact multiple lands exactly on its integer and a
/// non-multiple stays at least `1/workgroup_size` away from one.
// TODO(Compiler) do this in integer arithmetic once we have integer math nodes:
// three nodes and a float round-trip for one integer division is a wart, and
// `DtnMathExpression` is float-only today. See [[Integer Math Nodes]].
fn workgroup_count_for(
    graph: &mut IrGraph,
    invocations: OutputPin<DtyInt>,
    workgroup_size: u32,
) -> Result<OutputPin<DtyInt>> {
    if workgroup_size == 1 {
        return Ok(invocations); // One invocation per workgroup - nothing to divide.
    }
    let as_float = {
        let mut convert = DtnConvertTo::<DtyFloat>::new_from(DataType::Int);
        convert.input.connect(invocations)?;
        graph.add_node(convert)
    };
    let divided = {
        let mut math = DtnMathExpression::new(format!("{{invocations}} / {workgroup_size}.")); // So the final math expression is "{invocations} / 32", with invocations being an input pin
        math.input_pin("invocations")?.connect(as_float)?;
        graph.add_node(math)
    };
    let mut rounded = DtnConvertFloatToInt::new(RoundingMode::Ceil);
    rounded.float.connect(divided);
    Ok(graph.add_node(rounded))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::DtnLoadImage;
    use runtime::operations::prelude::{MipmapMode, SamplerFilter};
    use values::prelude::{FloatValue, IntValue, PathValue};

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
                ("invocation_count_x", DataType::Int),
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

    /// The pass allocates its storage textures, so their group can't also hold
    /// bindings the frontend binds.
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

    /// The whole path end-to-end: reflected pins reach the pass's bindings, the
    /// storage textures its outputs, and the result codegens.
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
            let count = graph.add_node(DtnConstant::new(IntValue(64)));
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
                    .connect(graph.add_node(DtnConstant::new(IntValue(64))));
            }
            assert!(graph.add_node(pass).is_err());
        }
    }

    /// What `workgroup_count_for`'s three nodes compute between them:
    /// `DtnConvertTo::<DtyFloat>` then `DtnMathExpression`'s division then
    /// `DtnConvertFloatToInt(Ceil)`. All f64 now, so every `u32` invocation
    /// count round-trips exactly (f64 is exact to 2^53).
    fn as_the_graph_computes_it(invocations: u32, workgroup_size: u32) -> u32 {
        if workgroup_size == 1 {
            return invocations; // The short-circuit, exact for every u32.
        }
        (invocations as f64 / workgroup_size as f64).ceil() as u32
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
            // The most invocations wgpu's default
            // `max_compute_workgroups_per_dimension` can ask for (65535 * 256),
            // the old f32 cliff at 2^24, and the top of the u32 range - none of
            // which f64 rounds.
            65535 * 256,
            1 << 24,
            (1 << 24) + 1,
            u32::MAX - 1,
        ];
        for workgroup_size in 1..=64u32 {
            let counts = (0..=256).chain(magnitudes.iter().flat_map(|magnitude| {
                let exact = magnitude - magnitude % workgroup_size;
                [exact - 1, exact, exact + 1, *magnitude]
            }));
            for invocations in counts {
                let count = u64::from(as_the_graph_computes_it(invocations, workgroup_size));
                let (invocations, workgroup_size) =
                    (u64::from(invocations), u64::from(workgroup_size));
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

    /// What used to be the f32 cliff: one past 2^24 an f32 could no longer
    /// represent every integer, so the count rounded down before the division
    /// and the dispatch came up a whole workgroup short. f64 is exact to 2^53,
    /// which is past the whole u32 range, so the division is now exact
    /// everywhere - covered exhaustively above, and stated here because the
    /// limitation was documented and someone will look for it.
    #[test]
    fn the_old_f32_ceiling_is_now_exact() {
        let invocations = (1 << 24) + 1;
        assert_eq!(as_the_graph_computes_it(invocations, 2), (1 << 23) + 1);
        assert_eq!(
            as_the_graph_computes_it(invocations, 2),
            invocations.div_ceil(2)
        );
    }
}
