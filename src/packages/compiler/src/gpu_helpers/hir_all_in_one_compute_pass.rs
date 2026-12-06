use super::UniformFields;
use crate::hir_graph::{HirNode, *};
use crate::ir::*;
use crate::parse_wgsl::parse_wgsl_we_wrote;
use crate::pin::*;
use crate::shader_interface::{
    ShaderInterface, TextureReads, WrittenBindingKind, reflect_compute_workgroup_size,
};
use runtime::operations::prelude::{
    BindingAccess, DataType, DtyCount, DtyImageSize, ShaderStage, WorkgroupsPastLimit, WriteMode,
};
use runtime::operations::wgpu;
use slots::Encoding;
use utils::{OptionExt, Result, internal_error};

/// A whole compute dispatch from just a compute shader, as a composite HirNode: a
/// blackbox with named, typed pins that appends its IrNodes into the caller's
/// graph (`expand_into`). `new` reflects the shader's entire bind-group
/// interface - one flat, name-addressed pin per entry (a texture, a sampler, a
/// storage texture or buffer, an individual uniform-buffer field), reached
/// through the inherited `InputPinGroup::input_pin(name)` - plus one **output** per
/// binding the shader writes, named after it: the next version of what its pin
/// consumed.
///
/// ```ignore
/// let reads = TextureReads::ByName(vec![("t_source".into(), AcceptedEncodings::only(encoding))]);
/// let mut pass = HirAllInOneComputePass::new(COMPUTE_WGSL, reads, &[("output_tex", encoding)])?;
/// pass.output_size()?.connect(render_size);
/// pass.invocation_count_x.connect(width);
/// pass.set_invocation_count_y(height);
/// pass.input_pin("t_source")?.connect(image)?;
/// let written = graph.add_node(pass)?.output_pin_named("output_tex")?;
/// ```
///
/// A write-only storage texture left unwired gets a fresh target of
/// `output_size` in the format the shader declares, holding the encoding its
/// maker declares; one wired keeps the texels the shader does not write. A `read_write` texture and every storage buffer
/// must be wired: there is no fresh content to start from.
///
/// A storage `u32` is a count (`var<storage, read> count: u32`), its pin and
/// output a `Count`; an `atomic<u32>` the shader appends elements through is
/// one it writes, which `buffer_counted_by` makes the length of the buffer
/// it appends into - a Table whose rows the GPU alone counts - and a count it
/// writes counting no buffer is bounded by one through `count_bounded_by`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirAllInOneComputePass {
    pub label: Option<String>,
    /// The size of the fresh target given to every unwired write-only storage
    /// texture. Exists only when the shader has a write-only storage texture.
    // TODO(Compiler) one size for all of them is a placeholder - a shader writing
    // several storage textures may well want them at different sizes (a reduction
    // writing a full-size result and a 1x1 summary). Wiring a target of the
    // wanted size to each pin already expresses it; only this convenience
    // collapses them.
    #[hir_node(no_setter)]
    pub(crate) output_size: Option<InputPin<DtyImageSize>>,
    /// How many shader invocations to run, *not* how many workgroups - those are
    /// derived by dividing by the reflected `@workgroup_size`. `x` is required;
    /// an absent `y` or `z` means 1. An `x` only known on the GPU dispatches
    /// indirectly: the shader then binds that count to bound its
    /// invocations, the dispatch rounding up to whole workgroups.
    pub invocation_count_x: InputPin<DtyCount>,
    pub(crate) invocation_count_y: Option<InputPin<DtyCount>>,
    pub(crate) invocation_count_z: Option<InputPin<DtyCount>>,
    /// Spread over rows of workgroups where its shader's entry point takes `num_workgroups` and
    /// is a row of invocations, refused otherwise ([`reflect_workgroups_past_limit`]).
    workgroups_past_limit: WorkgroupsPastLimit,
    /// One flat, name-addressed pin per shader entry, built by `new` from the
    /// reflected interface - callers go through the inherited `input_pin(name)`.
    pub(crate) inputs: Vec<InputPin<TypedAtConstruction>>,
    compute_wgsl: String,
    workgroup_size: [u32; 3],
    interface: ShaderInterface,
    /// The written buffers whose length is a count (`buffer_counted_by`).
    counted: Vec<CountedBuffer>,
    /// The written counts a buffer bounds (`count_bounded_by`).
    bounded: Vec<BoundedCount>,
}

/// A written buffer holding as many elements as a count says, by their
/// binding names.
#[derive(Debug, Clone)]
struct CountedBuffer {
    buffer: String,
    count: String,
}

/// A written count, and the storage buffer bounding it, by their binding
/// names.
#[derive(Debug, Clone)]
struct BoundedCount {
    count: String,
    buffer: String,
}

impl HirAllInOneComputePass {
    /// Reflects `compute_wgsl`'s whole bind-group interface: every binding
    /// becomes a named input pin (typed like `HirFullscreenPass`'s, a storage
    /// buffer as a `Buffer` of what its array holds), and each binding the shader writes an
    /// output named after it. Errs on a duplicate input name or a shader with
    /// no single `@compute` entry point. `texture_reads` says what each
    /// texture it samples reads, and errs when one is undeclared;
    /// `written_textures` the encoding each storage texture it writes holds,
    /// by binding name, and errs when one is undeclared or its format doesn't
    /// admit it. The WGSL is ours: a user's goes through
    /// `parse_validated_wgsl` first.
    pub fn new(
        compute_wgsl: &str,
        texture_reads: TextureReads,
        written_textures: &[(&str, Encoding)],
    ) -> Result<Self> {
        let module = parse_wgsl_we_wrote(compute_wgsl, "the compute shader")?;
        let workgroup_size = reflect_compute_workgroup_size(&module)?;
        let workgroups_past_limit = reflect_workgroups_past_limit(&module, workgroup_size);
        let (interface, inputs) = ShaderInterface::reflect(
            &[(&module, wgpu::ShaderStages::COMPUTE)],
            Self::DECLARED_PIN_NAMES,
            texture_reads,
            written_textures,
        )?;
        let has_write_only_texture = interface
            .written_bindings()
            .iter()
            .any(|written| matches!(written.kind, WrittenBindingKind::WriteOnlyTexture { .. }));

        let mut pass = hir_all_in_one_compute_pass_with_pins!({
            label: None,
            inputs,
            compute_wgsl: compute_wgsl.to_owned(),
            workgroup_size,
            workgroups_past_limit,
            interface,
            counted: Vec::new(),
            bounded: Vec::new(),
        });
        pass.output_size = has_write_only_texture.then(|| InputPin::new("output_size"));
        Ok(pass)
    }

    /// Declares that the written buffer `buffer` holds as many elements as
    /// the count `count` says: one the shader writes, appending the elements
    /// through it, or one it reads, writing as many elements as it says. The
    /// buffer it outputs holds that count's elements, its capacity the buffer
    /// wired in. Errs on a name no written buffer, or no count, has, and on a
    /// buffer already counted.
    pub fn buffer_counted_by(&mut self, buffer: &str, count: &str) -> Result<()> {
        let written_type = (self.interface.written_bindings().iter())
            .find(|written| written.name == buffer)
            .map(|written| written.data_type.clone());
        let is_count = (self.inputs.iter())
            .any(|pin| pin.name == count && pin.pin_type() == DataType::COUNT.into());
        match written_type {
            Some(buffer_type) if buffer_type != DataType::COUNT && is_count => {}
            _ => {
                return Err(internal_error!(
                    "the shader writes no buffer '{buffer}' counted by a count '{count}'"
                ));
            }
        }
        if self.counted.iter().any(|counted| counted.buffer == buffer) {
            return Err(internal_error!(
                "the written buffer '{buffer}' is declared counted twice"
            ));
        }
        self.counted.push(CountedBuffer {
            buffer: buffer.to_owned(),
            count: count.to_owned(),
        });
        Ok(())
    }

    /// Declares that the written count `count` is at most what the storage
    /// buffer `buffer`, read or written, holds: a count the shader writes
    /// counting no buffer, which a dispatch by it needs bounded. Errs on a
    /// name no written count, or no buffer, has.
    pub fn count_bounded_by(&mut self, count: &str, buffer: &str) -> Result<()> {
        let is_written_count = (self.interface.written_bindings().iter())
            .any(|written| written.name == count && written.data_type == DataType::COUNT);
        let is_buffer = (self.inputs.iter()).any(|pin| {
            pin.name == buffer
                && (pin.pin_type().as_data_slot())
                    .is_some_and(|slot_type| slot_type.column_type().is_some())
        });
        if !(is_written_count && is_buffer) {
            return Err(internal_error!(
                "the shader writes no count '{count}' that a buffer '{buffer}' it binds could bound"
            ));
        }
        self.bounded.push(BoundedCount {
            count: count.to_owned(),
            buffer: buffer.to_owned(),
        });
        Ok(())
    }

    /// The size of the fresh targets of unwired write-only storage textures.
    /// Errs when the shader has none.
    pub fn output_size(&mut self) -> Result<&mut InputPin<DtyImageSize>> {
        self.output_size.as_mut().with_internal_context(|| {
            "the compute shader writes no write-only storage texture, so the pass has no 'output_size'".to_owned()
        })
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    // The expanded `HirComputePass` outputs its written bindings in the order
    // it binds them, which `expand_into` makes `written_bindings()`'s.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        self.interface
            .written_bindings()
            .iter()
            .map(|written| OutputPinSpec::new(written.name.clone(), written.data_type.clone()))
            .collect()
    }
}

impl UniformFields for HirAllInOneComputePass {
    fn interface_and_inputs(
        &mut self,
    ) -> (&mut ShaderInterface, &mut [InputPin<TypedAtConstruction>]) {
        (&mut self.interface, &mut self.inputs)
    }
}

impl TypedHirNode for HirAllInOneComputePass {
    type Outputs = Result<OutputPins>;
    fn expand_into(mut self, graph: &mut IrGraph) -> Result<OutputPins> {
        let label_prefix = self.label.as_deref().unwrap_or("Compute Pass").to_owned();

        let fresh_targets = self.plug_unwired_written_bindings(graph)?;
        let written_types: Vec<(String, DataType)> = self
            .interface
            .written_bindings()
            .iter()
            .map(|written| (written.name.clone(), written.data_type.clone()))
            .collect();
        // The bindings come out in reflection order, as `written_bindings()`
        // does, so the atomic's outputs - its written bindings in the order it
        // binds them, each of its written type - are this HirNode's
        // `output_pin_specs` by construction.
        let (layouts, mut bindings) =
            self.interface
                .add_to_graph(graph, self.inputs, &label_prefix)?;
        for binding in &mut bindings {
            // A fresh target's content is dead: a shared one is replaced,
            // never copied.
            if fresh_targets.contains(&binding.name) {
                binding.access = BindingAccess::Write(WriteMode::Overwrite);
            }
            if let Some((_, written_type)) =
                written_types.iter().find(|(name, _)| *name == binding.name)
            {
                binding.resource = binding.resource.clone().typed_as(written_type.clone());
            }
        }
        for CountedBuffer { buffer, count } in &self.counted {
            let location = bindings
                .iter()
                .find(|binding| binding.name == *count)
                .map(|binding| binding.location)
                .with_internal_context(|| format!("the pass binds no count '{count}'"))?;
            let binding = bindings
                .iter_mut()
                .find(|binding| binding.name == *buffer)
                .with_internal_context(|| format!("the pass binds no buffer '{buffer}'"))?;
            binding.counted_by = Some(location);
        }
        for BoundedCount { count, buffer } in &self.bounded {
            let location = (bindings.iter())
                .find(|binding| binding.name == *buffer)
                .map(|binding| binding.location)
                .with_internal_context(|| format!("the pass binds no buffer '{buffer}'"))?;
            let binding = (bindings.iter_mut())
                .find(|binding| binding.name == *count)
                .with_internal_context(|| format!("the pass binds no count '{count}'"))?;
            binding.bounded_by = Some(location);
        }

        let pipeline = {
            let mut pipeline = HirComputePipeline::new();
            pipeline.label = Some(label_prefix.clone());
            pipeline
                .compute_shader
                .connect(graph.add_node(HirShaderModule::wgsl(
                    self.compute_wgsl,
                    ShaderStage::Compute,
                )));
            layouts.connect_to_compute_pipeline(&mut pipeline);
            graph.add_node(pipeline)
        };

        let compute_pass = {
            let mut pass = HirComputePass::new(self.workgroup_size)?;
            pass.label = self.label;
            pass.workgroups_past_limit = self.workgroups_past_limit;
            pass.pipeline.connect(pipeline);
            pass.add_bindings(bindings);
            pass.invocation_count_x
                .connect(self.invocation_count_x.require_producer()?);
            if let Some(pin) = &self.invocation_count_y {
                pass.set_invocation_count_y(pin.require_producer()?);
            }
            if let Some(pin) = &self.invocation_count_z {
                pass.set_invocation_count_z(pin.require_producer()?);
            }
            graph.add_node(pass)
        };
        Ok(compute_pass)
    }
}

impl HirAllInOneComputePass {
    /// A fresh target of `output_size` for each unwired write-only storage
    /// texture, so a pass writing a new image needs no wiring; every other
    /// written binding reads what it writes into, so it must be wired - only
    /// our code places this HirNode. Returns the names of the bindings given a
    /// fresh target.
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
                WrittenBindingKind::WriteOnlyTexture { stored } => {
                    let output_size = self
                        .output_size
                        .as_ref()
                        .with_internal_context(|| {
                            "a shader with a write-only storage texture has an 'output_size' pin"
                                .to_owned()
                        })?
                        .require_producer()?;
                    let target = {
                        let mut target = HirUninitializedImage::new(stored)?;
                        target.size.connect(output_size);
                        graph.add_node(target)
                    };
                    pin.connect(target)?;
                    fresh_targets.push(written.name.clone());
                }
                WrittenBindingKind::ReadWriteTexture | WrittenBindingKind::Buffer => {
                    return Err(internal_error!(
                        "the '{}' pin is unplugged: the shader reads and writes it, so the pass has no fresh content to start from",
                        written.name
                    ));
                }
            }
        }
        Ok(fresh_targets)
    }
}

/// What a pass of `module`, of `workgroup_size`, does past the GPU's limit of workgroups per
/// dimension: an entry point taking `num_workgroups` with a row of invocations per workgroup
/// reads it to compute its index from the rows its workgroups are spread over (the particle
/// kernels' `SPREAD_INDEX_WGSL`); any other reads its x alone, so would run a fraction of its
/// elements, and is refused.
fn reflect_workgroups_past_limit(
    module: &naga::Module,
    workgroup_size: [u32; 3],
) -> WorkgroupsPastLimit {
    let takes_num_workgroups = (module.entry_points.iter())
        .filter(|entry_point| entry_point.stage == naga::ShaderStage::Compute)
        .flat_map(|entry_point| &entry_point.function.arguments)
        .any(|argument| {
            argument.binding == Some(naga::Binding::BuiltIn(naga::BuiltIn::NumWorkGroups))
        });
    match (takes_num_workgroups, workgroup_size) {
        (true, [_, 1, 1]) => WorkgroupsPastLimit::SpreadOverY,
        _ => WorkgroupsPastLimit::Refused,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::HirLoadImage;
    use crate::test_utils::codegen_blocking;
    use runtime::operations::prelude::{
        BindingLocation, BindingResource, MipmapMode, Operation, SamplerFilter,
    };
    use slots::prelude::{IntegerValue, NumberValue, PathValue};
    use slots::{AcceptedEncodings, Stored};

    /// What the shaders under test read of the images fed to them, and write
    /// into their storage textures: their raw sRGB.
    const SRGB: Encoding = Encoding::SRGB_STRAIGHT_IN_RANGE;

    fn srgb() -> AcceptedEncodings {
        AcceptedEncodings::only(SRGB)
    }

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
        let pass = HirAllInOneComputePass::new(
            COMPUTE_WITH_EVERYTHING,
            TextureReads::All(srgb()),
            &[("output_tex", SRGB)],
        )
        .unwrap();
        let inputs: Vec<(&str, DataType)> = pass
            .input_pins()
            .iter()
            .map(|pin| (pin.name(), pin.pin_type().into_data_type().unwrap()))
            .collect();
        assert_eq!(
            inputs,
            vec![
                ("output_size", DataType::IMAGE_SIZE),
                ("invocation_count_x", DataType::COUNT),
                ("brightness", DataType::NUMBER),
                ("t_source", DataType::ANY_IMAGE),
                ("s_source", DataType::SAMPLER),
                ("output_tex", DataType::ANY_IMAGE),
            ]
        );
        let outputs: Vec<(String, DataType)> = pass
            .output_pin_specs()
            .into_iter()
            .map(|spec| (spec.name, spec.pin_type.into_data_type().unwrap()))
            .collect();
        // What its `rgba8unorm` format stores.
        assert_eq!(
            outputs,
            vec![("output_tex".to_owned(), DataType::COLOR_IMAGE)]
        );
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
        let mut pass = HirAllInOneComputePass::new(
            ACCUMULATING,
            TextureReads::All(srgb()),
            &[("accumulated", SRGB)],
        )
        .unwrap();
        let inputs: Vec<(&str, DataType)> = pass
            .input_pins()
            .iter()
            .map(|pin| (pin.name(), pin.pin_type().into_data_type().unwrap()))
            .collect();
        assert_eq!(
            inputs,
            vec![
                ("invocation_count_x", DataType::COUNT),
                ("weights", DataType::NUMBER_BUFFER),
                ("sums", DataType::NUMBER_BUFFER),
                ("accumulated", DataType::ANY_IMAGE),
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
        let mut pass = HirAllInOneComputePass::new(
            ACCUMULATING,
            TextureReads::All(srgb()),
            &[("accumulated", SRGB)],
        )
        .unwrap();
        pass.invocation_count_x
            .connect(graph.add_node(HirConstant::new(IntegerValue(4))));
        let buffer = zeroed_buffer(&mut graph);
        pass.input_pin("weights")
            .unwrap()
            .connect(buffer.clone())
            .unwrap();
        pass.input_pin("sums").unwrap().connect(buffer).unwrap();
        let image = rgba8_image(&mut graph);
        pass.input_pin("accumulated")
            .unwrap()
            .connect(image)
            .unwrap();
        let names_and_types = |specs: Vec<OutputPinSpec>| -> Vec<(String, DataType)> {
            specs
                .into_iter()
                .map(|spec| (spec.name, spec.pin_type.into_data_type().unwrap()))
                .collect()
        };
        let composite = names_and_types(pass.output_pin_specs());
        graph.add_node(pass).unwrap();
        let atomic = names_and_types(expanded_compute_pass(&graph).output_pin_specs());
        assert_eq!(composite, atomic);
    }

    /// Written bindings in two groups, with a read one and a uniform between
    /// them, come out of the atomic in `written_bindings()` order.
    #[test]
    fn the_atomic_outputs_follow_the_reflection_order_across_groups() {
        const TWO_GROUPS: &str = r"
struct Params { gain: f32 };
@group(0) @binding(0) var<storage, read_write> first: array<f32>;
@group(0) @binding(1) var<uniform> params: Params;
@group(1) @binding(0) var<storage, read> weights: array<f32>;
@group(1) @binding(1) var<storage, read_write> second: array<f32>;

@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3u) {
    first[id.x] += params.gain;
    second[id.x] += weights[id.x];
}
";
        let mut graph = IrGraph::new();
        let mut pass =
            HirAllInOneComputePass::new(TWO_GROUPS, TextureReads::All(srgb()), &[]).unwrap();
        pass.invocation_count_x
            .connect(graph.add_node(HirConstant::new(IntegerValue(4))));
        let buffer = zeroed_buffer(&mut graph);
        for name in ["first", "weights", "second"] {
            pass.input_pin(name)
                .unwrap()
                .connect(buffer.clone())
                .unwrap();
        }
        pass.input_pin("gain")
            .unwrap()
            .connect(graph.add_node(HirConstant::new(NumberValue(1.))))
            .unwrap();
        let written: Vec<String> = pass
            .interface
            .written_bindings()
            .iter()
            .map(|written| written.name.clone())
            .collect();
        graph.add_node(pass).unwrap();
        let atomic: Vec<String> = expanded_compute_pass(&graph)
            .output_pin_specs()
            .into_iter()
            .map(|spec| spec.name)
            .collect();
        assert_eq!(written, ["first", "second"]);
        assert_eq!(atomic, written);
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
            let mut pass = HirAllInOneComputePass::new(
                FILL,
                TextureReads::All(srgb()),
                &[("output_tex", SRGB)],
            )
            .unwrap();
            pass.output_size()
                .unwrap()
                .connect(graph.test_render_size_parameter());
            pass.invocation_count_x
                .connect(graph.add_node(HirConstant::new(IntegerValue(4))));
            if wire_target {
                let image = rgba8_image(&mut graph);
                pass.input_pin("output_tex")
                    .unwrap()
                    .connect(image)
                    .unwrap();
            }
            graph.add_node(pass).unwrap();
            expanded_compute_pass(&graph)
                .bindings
                .iter()
                .find(|binding| binding.access.is_write())
                .unwrap()
                .access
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

    /// The atomic the composite expanded into.
    fn expanded_compute_pass(graph: &IrGraph) -> &HirComputePass {
        graph
            .nodes
            .iter()
            .find_map(|node| match node {
                IrNode::ComputePass(pass) => Some(&**pass),
                _ => None,
            })
            .unwrap()
    }

    fn zeroed_buffer(graph: &mut IrGraph) -> OutputPin<TypedAtConstruction> {
        let buffer = HirZeroedBuffer::new(
            Stored::NUMBER_F32,
            BufferLengthSlot::count(graph.add_node(HirConstant::new(IntegerValue(4)))),
        )
        .unwrap();
        graph.add_node(buffer)
    }

    fn rgba8_image(graph: &mut IrGraph) -> OutputPin<TypedAtConstruction> {
        let mut image = HirUninitializedImage::new(Stored::SRGB_U8_STRAIGHT).unwrap();
        image.size.connect(graph.test_render_size_parameter());
        graph.add_node(image)
    }

    /// What a pass both reads and writes has no fresh content to start from,
    /// so it must be wired - each of them, by name.
    #[test]
    fn an_unwired_read_write_binding_errs() {
        for unwired in ["sums", "accumulated"] {
            let mut graph = IrGraph::new();
            let mut pass = HirAllInOneComputePass::new(
                ACCUMULATING,
                TextureReads::All(srgb()),
                &[("accumulated", SRGB)],
            )
            .unwrap();
            pass.invocation_count_x
                .connect(graph.add_node(HirConstant::new(IntegerValue(4))));
            let buffer = zeroed_buffer(&mut graph);
            pass.input_pin("weights")
                .unwrap()
                .connect(buffer.clone())
                .unwrap();
            if unwired != "sums" {
                pass.input_pin("sums").unwrap().connect(buffer).unwrap();
            }
            if unwired != "accumulated" {
                let image = rgba8_image(&mut graph);
                pass.input_pin("accumulated")
                    .unwrap()
                    .connect(image)
                    .unwrap();
            }
            assert!(graph.add_node(pass).is_err());
        }
    }

    /// A storage texture's format says how its numbers are stored, never what
    /// they mean: its pass declares that, and declaring nothing for one, or
    /// a meaning its format can't hold, is our bug.
    #[test]
    fn a_written_storage_texture_holds_an_encoding_its_format_admits() {
        let new = |written_textures: &[(&str, Encoding)]| {
            HirAllInOneComputePass::new(
                COMPUTE_WITH_EVERYTHING,
                TextureReads::All(srgb()),
                written_textures,
            )
        };
        assert!(new(&[("output_tex", SRGB)]).is_ok());
        assert!(new(&[]).is_err(), "undeclared");
        let radiance = Encoding::relative_radiance(slots::AlphaEncoding::Premultiplied);
        assert!(
            new(&[("output_tex", radiance)]).is_err(),
            "an 8-bit unorm holds no radiance"
        );
        assert!(
            new(&[("output_tex", SRGB), ("t_source", SRGB)]).is_err(),
            "a sampled texture is no written one"
        );
    }

    /// The whole path end-to-end: reflected pins reach the pass's bindings, the
    /// unwired storage texture gets a fresh target, and the result codegens.
    #[test]
    fn a_wired_pass_builds_a_graph_that_codegens() {
        let mut graph = IrGraph::new();
        let render_size = graph.test_render_size_parameter();

        let image = {
            let mut load = HirLoadImage::new();
            load.path
                .connect(graph.add_node(HirConstant::new(PathValue::new("dummy.png"))));
            graph.add_node(load).unwrap()
        };
        let sampler = {
            let mut sampler = HirSampler::new();
            let linear = graph.add_node(HirConstant::new(SamplerFilter::Linear));
            sampler.magnification.connect(linear);
            sampler.minification.connect(linear);
            sampler
                .mipmap_mode
                .connect(graph.add_node(HirConstant::new(MipmapMode::Off)));
            graph.add_node(sampler)
        };

        let compute_pass = {
            let mut pass = HirAllInOneComputePass::new(
                COMPUTE_WITH_EVERYTHING,
                TextureReads::All(srgb()),
                &[("output_tex", SRGB)],
            )
            .unwrap();
            pass.output_size().unwrap().connect(render_size);
            let count = graph.add_node(HirConstant::new(IntegerValue(64)));
            pass.invocation_count_x.connect(count);
            pass.set_invocation_count_y(count);
            pass.input_pin("t_source").unwrap().connect(image).unwrap();
            pass.input_pin("s_source")
                .unwrap()
                .connect(sampler)
                .unwrap();
            pass.input_pin("brightness")
                .unwrap()
                .connect(graph.add_node(HirConstant::new(NumberValue(0.5))))
                .unwrap();
            graph.add_node(pass).unwrap()
        };
        graph.set_output(compute_pass.output_pin_named("output_tex").unwrap());

        assert!(codegen_blocking(&graph).is_ok());
    }

    const APPENDING: &str = r"
@group(0) @binding(0) var<storage, read> source: array<f32>;
@group(0) @binding(1) var<storage, read_write> kept: array<f32>;
@group(0) @binding(2) var<storage, read_write> kept_count: atomic<u32>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
    if id.x < arrayLength(&source) && source[id.x] > 0.0 {
        kept[atomicAdd(&kept_count, 1u)] = source[id.x];
    }
}
";

    /// A storage `atomic<u32>` is a count, its pin and its output; the
    /// buffer appended through it is counted by it, which the pass's
    /// generated binding says, so the runtime gives the buffer that count as
    /// its length.
    #[test]
    fn a_buffer_appended_through_a_count_is_counted_by_it() {
        let mut graph = IrGraph::new();
        let mut pass = HirAllInOneComputePass::new(APPENDING, TextureReads::NONE, &[]).unwrap();
        assert!(pass.buffer_counted_by("kept_count", "kept").is_err());
        pass.buffer_counted_by("kept", "kept_count").unwrap();
        let count = graph.add_node(HirConstant::new(IntegerValue(4)));
        pass.invocation_count_x.connect(count);
        let buffer = zeroed_buffer(&mut graph);
        for name in ["source", "kept"] {
            pass.input_pin(name)
                .unwrap()
                .connect(buffer.clone())
                .unwrap();
        }
        pass.input_pin("kept_count")
            .unwrap()
            .connect(graph.add_node(HirConstant::new(IntegerValue(0))))
            .unwrap();
        let outputs: Vec<(String, DataType)> = pass
            .output_pin_specs()
            .into_iter()
            .map(|spec| (spec.name, spec.pin_type.into_data_type().unwrap()))
            .collect();
        assert_eq!(
            outputs,
            [
                ("kept".to_owned(), DataType::NUMBER_BUFFER),
                ("kept_count".to_owned(), DataType::COUNT)
            ]
        );
        let pass = graph.add_node(pass).unwrap();
        graph.set_output(pass.output_pin_named("kept").unwrap());
        let executable = codegen_blocking(&graph).unwrap();
        let counted_by = executable
            .entry_function()
            .code
            .operations
            .iter()
            .find_map(|op| match op {
                Operation::ComputePass(pass) => Some(pass),
                _ => None,
            })
            .unwrap()
            .bindings
            .iter()
            .find_map(|binding| match &binding.resource {
                BindingResource::StorageBuffer {
                    access: BindingAccess::Write(_),
                    counted_by,
                    ..
                } => Some(*counted_by),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            counted_by,
            Some(BindingLocation {
                group_index: 0,
                binding_index: 2
            })
        );
    }

    /// Unplugged is always an error, never "use a default".
    #[test]
    fn an_unplugged_required_pin_errs() {
        for connect_size in [false, true] {
            let mut graph = IrGraph::new();
            let mut pass = HirAllInOneComputePass::new(
                COMPUTE_WITH_EVERYTHING,
                TextureReads::All(srgb()),
                &[("output_tex", SRGB)],
            )
            .unwrap();
            if connect_size {
                pass.output_size()
                    .unwrap()
                    .connect(graph.test_render_size_parameter());
            } else {
                pass.invocation_count_x
                    .connect(graph.add_node(HirConstant::new(IntegerValue(64))));
            }
            assert!(graph.add_node(pass).is_err());
        }
    }

    /// A pass spreads its workgroups over rows only where its entry point reads how many there
    /// are, and runs a row of invocations: any other would compute its index from x alone.
    #[test]
    fn a_pass_spreads_over_rows_only_where_its_shader_reads_them() {
        let past_limit = |parameters: &str, size: &str| {
            let wgsl = format!(
                r"@group(0) @binding(0) var<storage, read_write> out: array<u32>;
@compute @workgroup_size({size}) fn main({parameters}) {{ out[0] = 1u; }}"
            );
            HirAllInOneComputePass::new(&wgsl, TextureReads::NONE, &[])
                .unwrap()
                .workgroups_past_limit
        };
        let reading_rows =
            "@builtin(global_invocation_id) id: vec3u, @builtin(num_workgroups) workgroups: vec3u";
        assert_eq!(
            past_limit(reading_rows, "64"),
            WorkgroupsPastLimit::SpreadOverY
        );
        assert_eq!(
            past_limit(reading_rows, "8, 8"),
            WorkgroupsPastLimit::Refused
        );
        assert_eq!(
            past_limit("@builtin(global_invocation_id) id: vec3u", "64"),
            WorkgroupsPastLimit::Refused
        );
    }
}
