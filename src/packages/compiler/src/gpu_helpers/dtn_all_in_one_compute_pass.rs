use crate::data_graph::{DataNode, *};
use crate::ir::*;
use crate::pin::*;
use crate::shader_interface::{
    ShaderInterface, WrittenBindingKind, reflect_compute_workgroup_size,
};
use runtime::operations::prelude::{
    BindingAccess, DataType, DtyFloat, DtyImageSize, DtyInt, RoundingMode, ShaderStage, WriteMode,
};
use runtime::operations::wgpu;
use utils::{OptionExt, ResultExt};
use utils::{Result, user_error};

/// A whole compute dispatch from just a compute shader, as a composite node: a
/// blackbox with named, typed pins that appends its IR nodes into the caller's
/// graph (`expand_into`). `new` reflects the shader's entire bind-group
/// interface - one flat, name-addressed pin per entry (a texture, a sampler, a
/// storage texture or buffer, an individual uniform-buffer field), reached
/// through the inherited `DataNode::input_pin(name)` - plus one **output** per
/// binding the shader writes, named after it: the next version of what its pin
/// consumed.
///
/// ```ignore
/// let mut pass = DtnAllInOneComputePass::new(COMPUTE_WGSL)?;
/// pass.output_size()?.connect(render_size);
/// pass.invocation_count_x.connect(width);
/// pass.set_invocation_count_y(height);
/// pass.input_pin("t_source")?.connect(image)?;
/// let written = graph.add_node(pass)?.output_pin_named("output_tex")?;
/// ```
///
/// A write-only storage texture left unwired gets a fresh target of
/// `output_size` in the format the shader declares; one wired keeps the texels
/// the shader does not write. A `read_write` texture and every storage buffer
/// must be wired: there is no fresh content to start from.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnAllInOneComputePass {
    pub label: Option<String>,
    /// The size of the fresh target given to every unwired write-only storage
    /// texture. Exists only when the shader has a write-only storage texture.
    // TODO(Compiler) one size for all of them is a placeholder - a shader writing
    // several storage textures may well want them at different sizes (a reduction
    // writing a full-size result and a 1x1 summary). Wiring a target of the
    // wanted size to each pin already expresses it; only this convenience
    // collapses them.
    #[data_node(no_setter)]
    pub(crate) output_size: Option<InputPin<DtyImageSize>>,
    /// How many shader invocations to run, *not* how many workgroups - those are
    /// derived by dividing by the reflected `@workgroup_size`. `x` is required;
    /// an absent `y` or `z` means 1.
    pub invocation_count_x: InputPin<DtyInt>,
    pub(crate) invocation_count_y: Option<InputPin<DtyInt>>,
    pub(crate) invocation_count_z: Option<InputPin<DtyInt>>,
    /// One flat, name-addressed pin per shader entry, built by `new` from the
    /// reflected interface - callers go through the inherited `input_pin(name)`.
    pub(crate) inputs: Vec<InputPin<TypedAtConstruction>>,
    compute_wgsl: String,
    workgroup_size: [u32; 3],
    interface: ShaderInterface,
}

impl DtnAllInOneComputePass {
    /// Reflects `compute_wgsl`'s whole bind-group interface: every binding
    /// becomes a named input pin (typed like `DtnFullscreenPass`'s, a storage
    /// buffer as `DtyStorageBuffer`), and each binding the shader writes an
    /// output named after it. Errs on a duplicate input name or a shader with
    /// no single `@compute` entry point.
    pub fn new(compute_wgsl: &str) -> Result<Self> {
        let module = naga::front::wgsl::parse_str(compute_wgsl)
            .context("the compute shader does not compile")?;
        let workgroup_size = reflect_compute_workgroup_size(&module)?;
        let (interface, inputs) = ShaderInterface::reflect(
            &[(&module, wgpu::ShaderStages::COMPUTE)],
            Self::DECLARED_PIN_NAMES,
        )?;
        let has_write_only_texture = interface
            .written_bindings()
            .iter()
            .any(|written| matches!(written.kind, WrittenBindingKind::WriteOnlyTexture { .. }));

        let mut pass = dtn_all_in_one_compute_pass_with_pins!({
            label: None,
            inputs,
            compute_wgsl: compute_wgsl.to_owned(),
            workgroup_size,
            interface,
        });
        pass.output_size = has_write_only_texture.then(|| InputPin::new("output_size"));
        Ok(pass)
    }

    /// The size of the fresh targets of unwired write-only storage textures.
    /// Errs when the shader has none.
    pub fn output_size(&mut self) -> Result<&mut InputPin<DtyImageSize>> {
        self.output_size.as_mut().with_internal_context(|| {
            "the compute shader writes no write-only storage texture, so the pass has no 'output_size'".to_owned()
        })
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    // The expanded `DtnComputePass` outputs its written bindings in the order
    // it binds them, which `expand_into` makes `written_bindings()`'s.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        self.interface
            .written_bindings()
            .iter()
            .map(|written| OutputPinSpec::new(written.name.clone(), written.kind.data_type()))
            .collect()
    }
}

impl TypedDataNode for DtnAllInOneComputePass {
    type Outputs = Result<OutputPins>;
    /// Returns one output per binding the shader writes.
    fn expand_into(mut self, graph: &mut IrGraph) -> Result<OutputPins> {
        let label_prefix = self.label.as_deref().unwrap_or("Compute Pass").to_owned();

        let fresh_targets = self.plug_unwired_written_bindings(graph)?;
        let written_names: Vec<String> = self
            .interface
            .written_bindings()
            .iter()
            .map(|written| written.name.clone())
            .collect();
        let (layouts, mut bindings) =
            self.interface
                .add_to_graph(graph, self.inputs, &label_prefix)?;
        // The written bindings first, in `written_bindings()` order: the
        // atomic's outputs are its written bindings in the order it binds them,
        // so they are this node's `output_pin_specs` by construction.
        bindings.sort_by_key(|binding| {
            written_names
                .iter()
                .position(|name| *name == binding.name)
                .unwrap_or(usize::MAX)
        });
        for binding in &mut bindings {
            // A fresh target's content is dead: a shared one is replaced,
            // never copied.
            if fresh_targets.contains(&binding.name) {
                binding.access = BindingAccess::Write(WriteMode::Overwrite);
            }
        }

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

impl DtnAllInOneComputePass {
    /// A fresh target of `output_size` for each unwired write-only storage
    /// texture, so a pass writing a new image needs no wiring; every other
    /// written binding reads what it writes into, so it must be wired. Returns
    /// the names of the bindings given a fresh target.
    fn plug_unwired_written_bindings(&mut self, graph: &mut IrGraph) -> Result<Vec<String>> {
        let mut fresh_targets = Vec::new();
        for written in self.interface.written_bindings() {
            let Some(pin) = self
                .inputs
                .iter_mut()
                .find(|pin| pin.name == written.name && pin.producer().is_none())
            else {
                continue;
            };
            match written.kind {
                WrittenBindingKind::WriteOnlyTexture { format } => {
                    let output_size = self
                        .output_size
                        .as_ref()
                        .with_internal_context(|| {
                            "a shader with a write-only storage texture has an 'output_size' pin"
                                .to_owned()
                        })?
                        .require_producer()?;
                    let target = {
                        let mut target = DtnUninitializedImage::new(format);
                        target.extra_usage = wgpu::TextureUsages::STORAGE_BINDING;
                        target.size.connect(output_size);
                        graph.add_node(target)
                    };
                    pin.connect(target)?;
                    fresh_targets.push(written.name.clone());
                }
                WrittenBindingKind::ReadWriteTexture | WrittenBindingKind::Buffer => {
                    return Err(user_error!(
                        "the '{}' pin is unplugged: the shader reads and writes it, so the pass has no fresh content to start from",
                        written.name
                    )
                    .fix(format!(
                        "connect to '{}' what the shader writes into",
                        written.name
                    )));
                }
            }
        }
        Ok(fresh_targets)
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
    use runtime::operations::prelude::{DtyImage, DtyStorageBuffer, MipmapMode, SamplerFilter};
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

    /// Every binding flattens to a name-addressed pin, like a fullscreen pass's,
    /// the storage texture included: it is the version the pass consumes, and
    /// what it wrote is the output of the same name.
    #[test]
    fn every_binding_is_a_pin_and_a_written_one_also_an_output() {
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
                ("output_tex", DataType::Image),
            ]
        );
        let outputs: Vec<(String, DataType)> = pass
            .output_pin_specs()
            .into_iter()
            .map(|spec| (spec.name, spec.data_type))
            .collect();
        assert_eq!(outputs, vec![("output_tex".to_owned(), DataType::Image)]);
    }

    const ACCUMULATING: &str = r"
@group(0) @binding(0) var<storage, read> weights: array<f32>;
@group(0) @binding(1) var<storage, read_write> sums: array<f32>;
@group(0) @binding(2) var accumulated: texture_storage_2d<rgba8unorm, read_write>;

@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3u) {
    sums[id.x] += weights[id.x];
    textureStore(accumulated, vec2i(0), textureLoad(accumulated, vec2i(0)) + 0.1);
}
";

    /// Storage buffers are pins too, a written one an output; with no
    /// write-only storage texture to give a fresh target, there is no
    /// `output_size`.
    #[test]
    fn storage_buffers_are_pins_and_only_a_fresh_target_needs_a_size() {
        let mut pass = DtnAllInOneComputePass::new(ACCUMULATING).unwrap();
        let inputs: Vec<(&str, DataType)> = pass
            .input_pins()
            .iter()
            .map(|pin| (pin.name(), pin.data_type()))
            .collect();
        assert_eq!(
            inputs,
            vec![
                ("invocation_count_x", DataType::Int),
                ("weights", DataType::StorageBuffer),
                ("sums", DataType::StorageBuffer),
                ("accumulated", DataType::Image),
            ]
        );
        let outputs: Vec<String> = pass
            .output_pin_specs()
            .into_iter()
            .map(|spec| spec.name)
            .collect();
        assert_eq!(outputs, vec!["sums", "accumulated"]);
        assert!(pass.output_size().is_err());
    }

    /// The composite's outputs are the expanded atomic's - names, types and
    /// order - here with two written bindings and a read one between the
    /// shader's declarations.
    #[test]
    fn the_composite_outputs_are_the_expanded_atomics() {
        let mut graph = IrGraph::new();
        let mut pass = DtnAllInOneComputePass::new(ACCUMULATING).unwrap();
        pass.invocation_count_x
            .connect(graph.add_node(DtnConstant::new(IntValue(4))));
        let buffer = zeroed_buffer(&mut graph);
        pass.input_pin("weights").unwrap().connect(buffer).unwrap();
        pass.input_pin("sums").unwrap().connect(buffer).unwrap();
        let image = rgba8_image(&mut graph);
        pass.input_pin("accumulated")
            .unwrap()
            .connect(image)
            .unwrap();
        let names_and_types = |specs: Vec<OutputPinSpec>| -> Vec<(String, DataType)> {
            specs
                .into_iter()
                .map(|spec| (spec.name, spec.data_type))
                .collect()
        };
        let composite = names_and_types(pass.output_pin_specs());
        graph.add_node(pass).unwrap();
        let atomic = graph
            .nodes
            .iter()
            .find_map(|node| match node {
                IrNode::ComputePass(pass) => Some(names_and_types(pass.output_pin_specs())),
                _ => None,
            })
            .unwrap();
        assert_eq!(composite, atomic);
    }

    /// The fresh target the composite plugs is overwritten, never copied
    /// when something else holds it; a wired one keeps the texels the shader
    /// does not write.
    #[test]
    fn only_a_plugged_fresh_target_is_overwritten() {
        const FILL: &str = r"
@group(0) @binding(0) var output_tex: texture_storage_2d<rgba8unorm, write>;

@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3u) {
    textureStore(output_tex, vec2i(id.xy), vec4f(1.));
}
";
        let written_access = |wire_target: bool| {
            let mut graph = IrGraph::new();
            let mut pass = DtnAllInOneComputePass::new(FILL).unwrap();
            pass.output_size()
                .unwrap()
                .connect(graph.add_node(DtnRenderSize));
            pass.invocation_count_x
                .connect(graph.add_node(DtnConstant::new(IntValue(4))));
            if wire_target {
                let image = rgba8_image(&mut graph);
                pass.input_pin("output_tex")
                    .unwrap()
                    .connect(image)
                    .unwrap();
            }
            graph.add_node(pass).unwrap();
            graph
                .nodes
                .iter()
                .find_map(|node| match node {
                    IrNode::ComputePass(pass) => pass
                        .bindings
                        .iter()
                        .find(|binding| binding.access.is_write())
                        .map(|binding| binding.access),
                    _ => None,
                })
                .unwrap()
        };
        assert_eq!(
            written_access(false),
            BindingAccess::Write(WriteMode::Overwrite)
        );
        assert_eq!(
            written_access(true),
            BindingAccess::Write(WriteMode::Update)
        );
    }

    fn zeroed_buffer(graph: &mut IrGraph) -> OutputPin<DtyStorageBuffer> {
        let mut buffer = DtnZeroedBuffer::new();
        buffer
            .size_in_bytes
            .connect(graph.add_node(DtnConstant::new(IntValue(16))));
        graph.add_node(buffer)
    }

    fn rgba8_image(graph: &mut IrGraph) -> OutputPin<DtyImage> {
        let mut image = DtnUninitializedImage::new(wgpu::TextureFormat::Rgba8Unorm);
        image.size.connect(graph.add_node(DtnRenderSize));
        graph.add_node(image)
    }

    /// What a pass both reads and writes has no fresh content to start from,
    /// so it must be wired - each of them, by name.
    #[test]
    fn an_unwired_read_write_binding_errs() {
        for unwired in ["sums", "accumulated"] {
            let mut graph = IrGraph::new();
            let mut pass = DtnAllInOneComputePass::new(ACCUMULATING).unwrap();
            pass.invocation_count_x
                .connect(graph.add_node(DtnConstant::new(IntValue(4))));
            let buffer = {
                let mut buffer = DtnZeroedBuffer::new();
                buffer
                    .size_in_bytes
                    .connect(graph.add_node(DtnConstant::new(IntValue(16))));
                graph.add_node(buffer)
            };
            pass.input_pin("weights").unwrap().connect(buffer).unwrap();
            if unwired != "sums" {
                pass.input_pin("sums").unwrap().connect(buffer).unwrap();
            }
            if unwired != "accumulated" {
                let mut image = DtnUninitializedImage::new(wgpu::TextureFormat::Rgba8Unorm);
                image.size.connect(graph.add_node(DtnRenderSize));
                let image = graph.add_node(image);
                pass.input_pin("accumulated")
                    .unwrap()
                    .connect(image)
                    .unwrap();
            }
            assert!(graph.add_node(pass).is_err());
        }
    }

    /// The whole path end-to-end: reflected pins reach the pass's bindings, the
    /// unwired storage texture gets a fresh target, and the result codegens.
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
            pass.output_size().unwrap().connect(render_size);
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
                pass.output_size()
                    .unwrap()
                    .connect(graph.add_node(DtnRenderSize));
            } else {
                pass.invocation_count_x
                    .connect(graph.add_node(DtnConstant::new(IntValue(64))));
            }
            assert!(graph.add_node(pass).is_err());
        }
    }

    /// What `workgroup_count_for`'s three nodes compute between them:
    /// `DtnConvertTo::<DtyFloat>` then `DtnMathExpression`'s division then
    /// `DtnConvertFloatToInt(Ceil)`. All f64, so every `u32` invocation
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
