use super::UniformFields;
use crate::hir_graph::{HirNode, *};
use crate::ir::*;
use crate::parse_wgsl::parse_wgsl_we_wrote;
use crate::pin::*;
use crate::shader_interface::{ColorOutputs, ShaderInterface, TextureReads, VertexAttributes};
use runtime::operations::prelude::{
    DataType, DtyColorAttachment, DtyCount, DtyDepthStencilAttachment, DtyIndexBuffer, DtyInteger,
    DtyVertexBuffer, IndexData, ShaderStage, WithDataType,
};
use runtime::operations::wgpu;
use slots::{Encoding, SlotType};
use utils::{Result, internal_error};

/// One draw of one mesh, as a composite HirNode - the vertex-buffer sibling of
/// `HirFullscreenPass`. `new` reflects both shader stages: the bind-group
/// interface becomes one flat, name-addressed pin per shader entry (a texture, a
/// sampler, or an individual uniform-buffer field, reached through the inherited
/// `InputPinGroup::input_pin(name)`), the vertex stage's `@location` inputs become the
/// attribute set `add_vertex_buffer` feeds by name, and the fragment stage's
/// `@location` outputs become the color targets `add_color_target` feeds by name.
/// Outputs one image per color target, plus `depth` when the pass depth-tests.
///
/// Baked and per-frame geometry are the same HirNode: `add_baked_vertex_buffer`
/// and `add_vertex_buffer` differ only in where the buffer comes from, and mix
/// freely (`163-Self-Describing Geometry Buffers.md`).
///
/// It also builds the pipeline, layouts and uniform buffers it needs, but it is named
/// for what it hands back rather than that machinery - see `144-Mesh Pass Naming.md`.
/// ```ignore
/// let mut pass = HirMeshPass::new(VERTEX_WGSL, FRAGMENT_WGSL, TextureReads::NONE)?;
/// pass.add_color_target("out", Stored::SRGB_U8_STRAIGHT, None, color_attachment)?;
/// pass.add_vertex_buffer(&["position"], wgpu::VertexStepMode::Vertex, positions)?;
/// pass.input_pin("view_proj")?.connect(view_proj)?; // a UBO field
/// let images = graph.add_node(pass)?;
/// ```
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirMeshPass {
    pub label: Option<String>,
    /// Defaults to filled triangles, no culling.
    pub primitive_state: wgpu::PrimitiveState,
    /// How the pass depth-tests, carrying the format of the buffer connected to
    /// `depth_stencil_attachment` - set both or neither. The HirNode can't read the
    /// producer's format, so keeping them equal is the caller's job;
    /// `expand_into` only checks they agree on presence. `None` means the pass
    /// doesn't depth-test at all. Build the usual one with
    /// `default_depth_stencil_state(format)`.
    pub depth_stencil_state: Option<wgpu::DepthStencilState>,
    pub(crate) depth_stencil_attachment: Option<InputPin<DtyDepthStencilAttachment>>,
    /// One flat, name-addressed pin per shader entry, built by `new` from the
    /// reflected interface - callers go through the inherited `input_pin(name)`.
    pub(crate) inputs: Vec<InputPin<TypedAtConstruction>>,
    /// The drawn range. All four absent by default, and the pass then draws
    /// every vertex and instance its buffers hold; connect one to draw a
    /// sub-range, or to animate it from a stored value. A vertex stage reading
    /// no attribute has no buffer to count, so it needs `vertex_end`.
    pub(crate) vertex_start: Option<InputPin<DtyInteger>>,
    pub(crate) vertex_end: Option<InputPin<DtyCount>>,
    pub(crate) instance_start: Option<InputPin<DtyInteger>>,
    pub(crate) instance_end: Option<InputPin<DtyCount>>,
    pub(crate) index_buffer: Option<InputPin<DtyIndexBuffer>>,
    vertex_wgsl: String,
    fragment_wgsl: String,
    interface: ShaderInterface,
    /// The vertex stage's `@location` inputs, in location order.
    vertex_attributes: VertexAttributes,
    /// In `add_vertex_buffer` order, which is the slot each buffer binds at: the
    /// pipeline's layouts and the pass's buffers are both built from this one
    /// list, so the two cannot fall out of step.
    #[hir_node(pin_in = "buffer")]
    vertex_buffers: Vec<VertexBufferSlot>,
    /// The fragment stage's `@location` outputs - the color targets this pass
    /// must feed, and what `add_color_target` resolves a name against.
    color_outputs: ColorOutputs,
    /// Appended by `add_color_target`, each attachment pin named after the
    /// fragment output its target feeds - which is also the matching output
    /// pin's name. Insertion order carries no meaning, they are matched by name.
    /// See `147-Color Attachments by Name.md` and `149-Bind Group Slots on Pins.md`.
    #[hir_node(pin_group)]
    color_targets: Vec<FedOutput>,
}

#[derive(Debug, Clone)]
struct VertexBufferSlot {
    /// Indices into `vertex_attributes`.
    attributes: Vec<usize>,
    step_mode: wgpu::VertexStepMode,
    buffer: InputPin<DtyVertexBuffer>,
}

/// A fragment output of the pass, and what it renders into.
#[derive(Debug, Clone)]
struct FedOutput {
    /// Index into `color_outputs`.
    output: usize,
    target: ColorTarget,
    blend: Option<wgpu::BlendState>,
    attachment: InputPin<DtyColorAttachment>,
}

/// Each output's attachment, then what gives its target at runtime, if anything does.
impl InputPinGroup for Vec<FedOutput> {
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        (self.iter())
            .flat_map(|fed| {
                std::iter::once(&fed.attachment as &dyn InputPinView).chain(fed.target.input_pins())
            })
            .collect()
    }

    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        (self.iter_mut())
            .flat_map(|fed| {
                std::iter::once(&mut fed.attachment as &mut dyn InputPinView)
                    .chain(fed.target.input_pins_mut())
            })
            .collect()
    }
}

impl HirMeshPass {
    /// Reflects both stages into the pass's pins - see the type's docs. Errs if
    /// either shader doesn't compile, if the vertex stage declares an input this
    /// can't feed from a float buffer, or if two shader entries flatten to the
    /// same pin name. `texture_reads` says what each texture the shaders
    /// sample reads, and errs when one is undeclared. The WGSL is ours: a
    /// user's goes through `parse_validated_wgsl` first.
    ///
    /// Reflection happens here, so a renderer drawing many meshes configures one
    /// pass and `clone`s it per draw rather than calling `new` in the loop.
    pub fn new(
        vertex_wgsl: &str,
        fragment_wgsl: &str,
        texture_reads: TextureReads,
    ) -> Result<Self> {
        let vertex_module = parse_wgsl_we_wrote(vertex_wgsl, "the vertex shader")?;
        let fragment_module = parse_wgsl_we_wrote(fragment_wgsl, "the fragment shader")?;
        let (interface, inputs) = ShaderInterface::reflect(
            &[
                (&vertex_module, wgpu::ShaderStages::VERTEX),
                (&fragment_module, wgpu::ShaderStages::FRAGMENT),
            ],
            Self::DECLARED_PIN_NAMES,
            texture_reads,
            &[],
        )?;

        Ok(hir_mesh_pass_with_pins!({
            label: None,
            primitive_state: wgpu::PrimitiveState::default(),
            depth_stencil_state: None,
            inputs,
            vertex_wgsl: vertex_wgsl.to_owned(),
            fragment_wgsl: fragment_wgsl.to_owned(),
            interface,
            vertex_attributes: VertexAttributes::reflect(&vertex_module)?,
            vertex_buffers: Vec::new(),
            color_outputs: ColorOutputs::reflect(&fragment_module)?,
            color_targets: Vec::new(),
        }))
    }

    /// Add one color target: how it stores what it holds, how the fragment's output blends
    /// into it (`None` replaces), and the attachment to render into. Every
    /// channel is written.
    ///
    /// `name` is the fragment output to feed, and also names the matching output
    /// pin (select it later with `output_pin_named(name)`). Call order is
    /// irrelevant - the slot comes from the shader's declared `@location`. A
    /// shader whose single output is unnamed (`-> @location(0) vec4f`) takes any
    /// name, since there is nothing to resolve against.
    /// See `147-Color Attachments by Name.md`.
    ///
    /// Errs on a name the fragment shader doesn't declare, an output already fed
    /// by another call, or a producer of the wrong data type.
    // TODO(Compiler) the attachment's producer is built from its own `Stored`, so it can still
    // disagree with the target's: build or verify the attachment from the `ColorTarget`, as
    // `ColorTarget::initial_color_attachment` does for the fullscreen pass.
    pub fn add_color_target<P: ConnectInto<DtyColorAttachment>>(
        &mut self,
        name: impl Into<String>,
        target: impl Into<ColorTarget>,
        blend: Option<wgpu::BlendState>,
        producer: P,
    ) -> Result<()>
    where
        P::Output: IntoConnectResult,
    {
        let name = name.into();
        let output = self.color_outputs.resolve(&name)?;
        if self.color_targets.iter().any(|spec| spec.output == output) {
            return Err(internal_error!("the '{name}' color target is already fed"));
        }
        // The shader's own name where it has one, so the output pin and the
        // shader agree; the caller's label stands in for an unnamed output.
        let name = self.color_outputs.name(output).unwrap_or(&name).to_owned();
        let (pin, result) = connected_pin(name, producer);
        self.color_targets.push(FedOutput {
            output,
            target: target.into(),
            blend,
            attachment: pin,
        });
        result.into_connect_result()
    }

    /// The name of the fragment stage's only color output - what its output pin is named - or
    /// `fallback` for one it does not name. Errs on a stage writing several.
    pub(crate) fn sole_color_output(&self, fallback: &str) -> Result<String> {
        if self.color_outputs.len() != 1 {
            return Err(internal_error!(
                "the fragment shader writes {} color outputs, where one was expected",
                self.color_outputs.len()
            ));
        }
        Ok(self.color_outputs.name(0).unwrap_or(fallback).to_owned())
    }

    /// The color targets in `@location` order, as indices into `color_targets`.
    fn color_order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.color_targets.len()).collect();
        order.sort_by_key(|index| {
            self.color_outputs
                .location(self.color_targets[*index].output)
        });
        order
    }

    /// `color_order`, refusing a pass that leaves a declared output unfed - wgpu
    /// wants every target the pipeline declares to have an attachment.
    fn verified_color_order(&self) -> Result<Vec<usize>> {
        if self.color_targets.len() != self.color_outputs.len() {
            let missing: Vec<&str> = (0..self.color_outputs.len())
                .filter(|output| !self.color_targets.iter().any(|spec| spec.output == *output))
                .filter_map(|output| self.color_outputs.name(output))
                .collect();
            // An unnamed output is necessarily the only one, so there is nothing
            // to list when that is the one left unfed.
            return Err(match missing.as_slice() {
                [] => internal_error!(
                    "the fragment shader writes a color output that no color target feeds - call add_color_target"
                ),
                missing => internal_error!(
                    "the fragment shader writes color outputs that no color target feeds: {} - add one for each",
                    missing.join(", ")
                ),
            });
        }
        Ok(self.color_order())
    }

    /// Feed one vertex buffer, holding `attributes` interleaved in the order
    /// given - a single name for the common one-attribute-per-buffer case.
    /// Offsets and stride are derived from the attributes' reflected component
    /// counts, and the buffer states its own element count, so nothing here
    /// needs to know how the data is packed in memory.
    ///
    /// Errs on an empty list, an attribute the shader doesn't declare, or one
    /// already fed by another buffer.
    pub fn add_vertex_buffer(
        &mut self,
        attributes: &[&str],
        step_mode: wgpu::VertexStepMode,
        producer: OutputPin<DtyVertexBuffer>,
    ) -> Result<()> {
        let attributes = self.verified_attributes(attributes)?;
        self.add_vertex_buffer_resolved(attributes, step_mode, producer);
        Ok(())
    }

    /// Declares that the vertex attribute `name` holds `encoding`, which its
    /// reflected type cannot tell (a colour in a `vec4f`). A vertex fetch
    /// converts nothing, so the buffer's producer writes it so. Errs on a name
    /// the vertex shader doesn't declare, or one it reads as another type.
    pub fn declare_vertex_attribute(&mut self, name: &str, encoding: Encoding) -> Result<()> {
        self.vertex_attributes.declare(name, encoding)
    }

    /// The per-frame `add_vertex_buffer` with names already resolved, so the baked
    /// path can resolve once and reuse the indices to derive its element count.
    fn add_vertex_buffer_resolved(
        &mut self,
        attributes: Vec<usize>,
        step_mode: wgpu::VertexStepMode,
        producer: OutputPin<DtyVertexBuffer>,
    ) {
        let mut buffer = InputPin::new(self.vertex_attributes.names(&attributes));
        buffer.connect(producer);
        self.vertex_buffers.push(VertexBufferSlot {
            attributes,
            step_mode,
            buffer,
        });
    }

    /// Feed one vertex buffer from data baked into the graph: builds the
    /// `HirVertexBuffer` holding it, with the element count the shader's declared
    /// attribute widths imply, and connects it.
    ///
    /// This is the only thing the baked path needs that a caller cannot do
    /// itself - the reflection that turns `data.len()` into an element count
    /// lives here - which is why it is a method taking a graph rather than a
    /// separate HirNode. Errs on the same three things `add_vertex_buffer` does,
    /// plus data the attributes' widths do not divide.
    pub fn add_baked_vertex_buffer(
        &mut self,
        graph: &mut impl GraphBuilder,
        attributes: &[&str],
        step_mode: wgpu::VertexStepMode,
        data: Vec<f32>,
    ) -> Result<()> {
        let attributes = self.verified_attributes(attributes)?;
        let element_count = self.vertex_attributes.element_count(&attributes, &data)?;
        let mut vertex_buffer = HirVertexBuffer::new(data, element_count);
        vertex_buffer.label = Some(self.vertex_attributes.names(&attributes));
        let producer = graph.add_node(vertex_buffer);
        self.add_vertex_buffer_resolved(attributes, step_mode, producer);
        Ok(())
    }

    /// Indices baked into the graph, as the counterpart to `set_index_buffer`.
    pub fn set_baked_indices(&mut self, graph: &mut impl GraphBuilder, indices: IndexData) {
        let mut index_buffer = HirIndexBuffer::new(indices);
        index_buffer.label = self.label.clone();
        self.set_index_buffer(graph.add_node(index_buffer));
    }

    /// Attribute names to indices, rejecting a name the shader doesn't declare
    /// and one another buffer already feeds - shared by both entry points.
    fn verified_attributes(&self, attributes: &[&str]) -> Result<Vec<usize>> {
        let attributes = self.vertex_attributes.resolve(attributes)?;
        for index in &attributes {
            if self
                .vertex_buffers
                .iter()
                .any(|buffer| buffer.attributes.contains(index))
            {
                return Err(internal_error!(
                    "the '{}' vertex attribute is already fed by another buffer",
                    self.vertex_attributes.name(*index)
                ));
            }
        }
        Ok(attributes)
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    /// In `@location` order, matching what the expanded render pass outputs.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        let mut pins: Vec<OutputPinSpec> = self
            .color_order()
            .into_iter()
            .map(|index| {
                let target = &self.color_targets[index];
                OutputPinSpec::new(
                    target.attachment.name.clone(),
                    DataType::Slot(SlotType::Leaf(target.target.image_type().clone())),
                )
            })
            .collect();
        if self.depth_stencil_attachment.is_some() {
            pins.push(OutputPinSpec::new("depth", DataType::DEPTH_IMAGE));
        }
        pins
    }
}

impl UniformFields for HirMeshPass {
    fn interface_and_inputs(
        &mut self,
    ) -> (&mut ShaderInterface, &mut [InputPin<TypedAtConstruction>]) {
        (&mut self.interface, &mut self.inputs)
    }
}

impl TypedHirNode for HirMeshPass {
    type Outputs = Result<OutputPins>;
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPins> {
        let label_prefix = self.label.as_deref().unwrap_or("Mesh Pass").to_owned();
        // A depth-only pass (a shadow map) renders into the depth buffer alone,
        // so color targets are optional - but rendering into nothing at all is a
        // mistake. See `143-Geometry Pass Everywhere.md`.
        if self.color_targets.is_empty() && self.depth_stencil_attachment.is_none() {
            return Err(internal_error!(
                "the pass renders into nothing - add a color target, or a depth attachment for a depth-only pass"
            ));
        }
        let depth_stencil_state = match (&self.depth_stencil_attachment, &self.depth_stencil_state)
        {
            (Some(_), Some(state)) => Some(state.clone()),
            (None, None) => None,
            (Some(_), None) => {
                return Err(internal_error!(
                    "a depth attachment is connected but `depth_stencil_state` is unset - the pipeline needs it to depth-test"
                ));
            }
            (None, Some(_)) => {
                return Err(internal_error!(
                    "`depth_stencil_state` is set but no depth attachment is connected - call `set_depth_stencil_attachment`"
                ));
            }
        };
        // The one place call order stops mattering: from here on, target N is
        // whatever the fragment shader declared at `@location(N)`.
        let color_order = self.verified_color_order()?;

        verify_vertex_buffers(
            &self.vertex_attributes,
            &self.vertex_buffers,
            self.vertex_end.is_some(),
        )?;

        let (layouts, bindings) = self
            .interface
            .add_to_graph(graph, self.inputs, &label_prefix)?;

        // TODO(Compiler) a renderer chaining one pass per mesh gets one copy of
        // these per mesh - identical shader modules, layouts and pipeline, since
        // only the buffers and material differ. Deduplicating identical IrNodes
        // belongs in the optimize phase (it would serve HirFullscreenPass too),
        // not in a "share your pipeline" knob on this HirNode.
        let pipeline = {
            let mut pipeline = HirRenderPipeline::new();
            pipeline.label = Some(label_prefix.clone());
            pipeline.primitive = self.primitive_state;
            for index in &color_order {
                let fed = &self.color_targets[*index];
                fed.target.add_to(&mut pipeline, fed.blend)?;
            }
            pipeline.depth_stencil_state = depth_stencil_state;
            pipeline.vertex_shader.connect(
                graph.add_node(HirShaderModule::wgsl(self.vertex_wgsl, ShaderStage::Vertex)),
            );
            pipeline
                .fragment_shader
                .connect(graph.add_node(HirShaderModule::wgsl(
                    self.fragment_wgsl,
                    ShaderStage::Fragment,
                )));
            pipeline.vertex_buffer_layouts = self
                .vertex_buffers
                .iter()
                .map(|buffer| {
                    self.vertex_attributes
                        .buffer_layout(&buffer.attributes, buffer.step_mode)
                })
                .collect::<Result<Vec<_>>>()?;
            layouts.connect_to_render_pipeline(&mut pipeline);
            graph.add_node(pipeline)
        };

        let render_pass = {
            let mut render_pass = HirRenderPass::new();
            render_pass.label = self.label;
            render_pass.pipeline.connect(pipeline);
            for index in color_order {
                let target = &self.color_targets[index];
                let pin = &target.attachment;
                render_pass.add_color_attachment(
                    pin.name.clone(),
                    pin.require_producer()?,
                    target.target.image_type().clone(),
                );
            }
            if let Some(pin) = self.depth_stencil_attachment {
                render_pass.set_depth_stencil_attachment(pin.require_producer()?);
            }
            render_pass.add_bindings(bindings)?;
            // Same list the layouts came from, so the Nth buffer binds the slot
            // the Nth layout describes.
            for slot in self.vertex_buffers {
                render_pass.add_vertex_buffer(slot.buffer.require_producer()?);
            }
            if let Some(pin) = self.index_buffer {
                render_pass.set_index_buffer(pin.require_producer()?);
            }

            // Each draw-range pin is forwarded only when the caller added it.
            // Absent means "everything the buffers hold", which the pass resolves
            // at execute from the counts the buffers carry - so there is no count
            // to compute, and nothing here to get wrong.
            if let Some(pin) = self.vertex_start {
                render_pass.set_vertex_start(draw_range_producer(&pin)?);
            }
            if let Some(pin) = self.vertex_end {
                render_pass.set_vertex_end(draw_range_producer(&pin)?);
            }
            if let Some(pin) = self.instance_start {
                render_pass.set_instance_start(draw_range_producer(&pin)?);
            }
            if let Some(pin) = self.instance_end {
                render_pass.set_instance_end(draw_range_producer(&pin)?);
            }

            graph.add_node(render_pass)
        };
        Ok(render_pass)
    }
}

/// The producer wired into an optional draw-range pin. Absent (`None`) is how the
/// caller says "draw everything", so a pin that exists and is unplugged is a
/// forgotten connection rather than a default (`guidelines/ir-architecture.md`).
fn draw_range_producer<K: StaticPinKind + WithDataType>(pin: &InputPin<K>) -> Result<OutputPin<K>> {
    pin.producer().ok_or_else(|| {
        internal_error!(
            "the '{}' pin was added but left unplugged - connect it, or drop it to draw everything",
            pin.name
        )
    })
}

/// Checks each attribute the vertex stage declares is fed by exactly one buffer,
/// and that the vertices drawn are counted: by `vertex_end` when the pass has
/// it, else by a per-vertex buffer. A vertex stage generating its geometry from
/// `@builtin(vertex_index)` alone - a sprite's quad - has neither attribute nor
/// buffer, and draws `vertex_end` vertices. Whether the buffers *agree* on how
/// many elements they hold is checked at execute instead, where a per-frame
/// buffer's count is also known.
fn verify_vertex_buffers(
    attributes: &VertexAttributes,
    buffers: &[VertexBufferSlot],
    has_vertex_end: bool,
) -> Result<()> {
    for index in 0..attributes.len() {
        if !buffers
            .iter()
            .any(|buffer| buffer.attributes.contains(&index))
        {
            return Err(internal_error!(
                "the '{}' vertex attribute was not fed - every @location the vertex shader declares needs a buffer (pass zeros if the model has none)",
                attributes.name(index)
            ));
        }
    }

    if !has_vertex_end
        && !buffers
            .iter()
            .any(|buffer| buffer.step_mode == wgpu::VertexStepMode::Vertex)
    {
        return Err(internal_error!(
            "the pass has no per-vertex buffer and no `vertex_end` - nothing says how many vertices it draws"
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu_helpers::HirInitialColorAttachment;
    use crate::image::HirLoadImage;
    use crate::test_utils::codegen_blocking;
    use runtime::operations::prelude::{IndexData, MipmapMode, Operation, SamplerFilter};
    use slots::prelude::{ColorValue, Matrix4Value, NumberValue, PathValue, Vector4Value};
    use slots::{AcceptedEncodings, Encoding, Stored, ValueType};

    /// What the shaders under test read of the images fed to them: their raw
    /// sRGB.
    fn srgb() -> AcceptedEncodings {
        AcceptedEncodings::only(Encoding::SRGB_STRAIGHT_IN_RANGE)
    }

    const VERTEX: &str = r"
struct VertexInput {
    @location(0) position: vec3f,
    @location(1) uv: vec2f,
};
struct Camera { view_proj: mat4x4f };
@group(1) @binding(0) var<uniform> camera: Camera;

@vertex
fn main(model: VertexInput) -> @builtin(position) vec4f {
    return camera.view_proj * vec4f(model.position, model.uv.x);
}
";

    const FRAGMENT: &str = r"
struct Material { tint: vec4f, roughness: f32 };
@group(0) @binding(0) var<uniform> material: Material;
@group(0) @binding(1) var t_base_color: texture_2d<f32>;
@group(0) @binding(2) var s_base_color: sampler;

@fragment
fn main() -> @location(0) vec4f {
    return textureSample(t_base_color, s_base_color, vec2f(0.0)) * material.tint * material.roughness;
}
";

    /// Three attributes of differing widths, for the packing test.
    const PACKED_VERTEX: &str = r"
@vertex
fn main(
    @location(0) position: vec3f,
    @location(1) uv: vec2f,
    @location(2) normal: vec3f,
) -> @builtin(position) vec4f {
    return vec4f(position + normal, uv.x);
}
";

    /// One per-vertex and one per-instance attribute.
    const INSTANCED_VERTEX: &str = r"
@vertex
fn main(
    @location(0) position: vec2f,
    @location(1) offset: vec2f,
) -> @builtin(position) vec4f {
    return vec4f(position + offset, 0.0, 1.0);
}
";

    const BARE_FRAGMENT: &str = r"
@fragment
fn main() -> @location(0) vec4f { return vec4f(1.0); }
";

    /// A stand-in geometry producer: these tests are about the pass's wiring, and
    /// what fills the buffer is another HirNode's business.
    fn vertex_buffer_producer() -> OutputPin<DtyVertexBuffer> {
        OutputPin::new(OutputPinAddress::new(NodeIndex(0)))
    }

    fn color_attachment_producer() -> OutputPin<TypedAtConstruction> {
        OutputPin::new_typed(
            OutputPinAddress::new(NodeIndex(0)),
            DataType::COLOR_ATTACHMENT,
        )
    }

    /// Both stages flatten into one name-addressed pin set: the fragment UBO's
    /// fields, its bindings, and the vertex UBO's field. Vertex attributes are
    /// deliberately *not* pins - they carry CPU data, fed by `add_vertex_buffer`.
    #[test]
    fn reflects_both_stages_into_typed_pins() {
        let pass = HirMeshPass::new(VERTEX, FRAGMENT, TextureReads::All(srgb())).unwrap();
        let names_and_types: Vec<(&str, DataType)> = pass
            .input_pins()
            .iter()
            .map(|pin| (pin.name(), pin.pin_type().into_data_type().unwrap()))
            .collect();
        assert_eq!(
            names_and_types,
            vec![
                ("tint", DataType::VECTOR4),
                ("roughness", DataType::NUMBER),
                ("t_base_color", DataType::ANY_IMAGE),
                ("s_base_color", DataType::SAMPLER),
                ("view_proj", DataType::MATRIX4),
            ]
        );
    }

    /// A shader entry named like one of the HirNode's own pins would shadow it
    /// in the flat `input_pin` namespace.
    #[test]
    fn a_binding_named_like_a_declared_pin_errs() {
        assert!(
            HirMeshPass::new(
                VERTEX,
                r"
@group(0) @binding(0) var depth_stencil_attachment: texture_2d<f32>;
@group(0) @binding(1) var s: sampler;

@fragment
fn main() -> @location(0) vec4f {
    return textureSample(depth_stencil_attachment, s, vec2f(0.0));
}
",
                TextureReads::All(srgb()),
            )
            .is_err()
        );
    }

    #[test]
    fn feeding_an_undeclared_attribute_errs() {
        let mut pass = HirMeshPass::new(VERTEX, FRAGMENT, TextureReads::All(srgb())).unwrap();
        assert!(
            pass.add_vertex_buffer(
                &["tangent"],
                wgpu::VertexStepMode::Vertex,
                vertex_buffer_producer()
            )
            .is_err()
        );
    }

    #[test]
    fn an_attribute_fed_twice_errs() {
        let mut pass = HirMeshPass::new(VERTEX, FRAGMENT, TextureReads::All(srgb())).unwrap();
        pass.add_vertex_buffer(
            &["position"],
            wgpu::VertexStepMode::Vertex,
            vertex_buffer_producer(),
        )
        .unwrap();
        assert!(
            pass.add_vertex_buffer(
                &["position"],
                wgpu::VertexStepMode::Vertex,
                vertex_buffer_producer()
            )
            .is_err()
        );
    }

    /// The pipeline demands a buffer at every declared `@location`, and the HirNode
    /// will not invent one - an absent attribute is indistinguishable from a
    /// forgotten one, so the caller decides.
    #[test]
    fn an_unfed_attribute_errs() {
        // `position` is fed by `drawable_pass`, `uv` is not.
        let mut pass = drawable_pass();
        pass.add_color_target(
            "out",
            Stored::SRGB_U8_STRAIGHT,
            None,
            color_attachment_producer(),
        )
        .unwrap();
        assert!(IrGraph::new().add_node(pass).is_err());
    }

    #[test]
    fn a_pass_with_no_per_vertex_buffer_errs() {
        let mut pass =
            HirMeshPass::new(INSTANCED_VERTEX, BARE_FRAGMENT, TextureReads::All(srgb())).unwrap();
        pass.add_vertex_buffer(
            &["offset"],
            wgpu::VertexStepMode::Instance,
            vertex_buffer_producer(),
        )
        .unwrap();
        // `position` is unfed, so this errors on coverage - but either way the
        // pass must refuse to draw nothing.
        assert!(IrGraph::new().add_node(pass).is_err());
    }

    #[test]
    fn a_pass_rendering_into_nothing_errs() {
        let mut pass = HirMeshPass::new(VERTEX, FRAGMENT, TextureReads::All(srgb())).unwrap();
        pass.add_vertex_buffer(
            &["position"],
            wgpu::VertexStepMode::Vertex,
            vertex_buffer_producer(),
        )
        .unwrap();
        pass.add_vertex_buffer(
            &["uv"],
            wgpu::VertexStepMode::Vertex,
            vertex_buffer_producer(),
        )
        .unwrap();
        assert!(IrGraph::new().add_node(pass).is_err());
    }

    /// A draw-range pin that exists but was never wired is a forgotten
    /// connection, never a silent "draw everything" - absence is spelled `None`.
    /// Built by hand because the generated setter always connects; the guard
    /// exists for whatever else may one day construct a pin (project load, the
    /// editor adding a pin before it is wired).
    #[test]
    fn an_added_but_unplugged_draw_range_pin_errs() {
        let mut pass = drawable_pass();
        pass.add_vertex_buffer(
            &["uv"],
            wgpu::VertexStepMode::Vertex,
            vertex_buffer_producer(),
        )
        .unwrap();
        pass.add_color_target(
            "out",
            Stored::SRGB_U8_STRAIGHT,
            None,
            color_attachment_producer(),
        )
        .unwrap();
        pass.vertex_end = Some(InputPin::new("vertex_end"));
        assert!(IrGraph::new().add_node(pass).is_err());
    }

    /// A depth attachment and `depth_stencil_state` are set together or not at
    /// all; either one alone would mean an invalid pipeline or a silently
    /// dropped depth test.
    #[test]
    fn a_depth_attachment_without_its_state_errs() {
        let mut pass = fully_fed_pass();
        pass.set_depth_stencil_attachment(OutputPin::new_typed(
            OutputPinAddress::new(NodeIndex(0)),
            DataType::DEPTH_STENCIL_ATTACHMENT,
        ))
        .unwrap();
        assert!(IrGraph::new().add_node(pass).is_err());
    }

    #[test]
    fn a_depth_state_without_an_attachment_errs() {
        let mut pass = fully_fed_pass();
        pass.depth_stencil_state = Some(default_depth_stencil_state(
            wgpu::TextureFormat::Depth32Float,
        ));
        assert!(IrGraph::new().add_node(pass).is_err());
    }

    /// A shadow map renders into the depth buffer alone, so a pass with no color
    /// target is legal - only the truly attachment-less pass is an error. Its
    /// fragment stage writes no `@location`, matching the empty color targets.
    #[test]
    fn a_depth_only_pass_needs_no_color_target() {
        let mut pass = HirMeshPass::new(
            PACKED_VERTEX,
            r"
        @fragment
        fn main() {}
        ",
            TextureReads::All(srgb()),
        )
        .unwrap();
        pass.add_vertex_buffer(
            &["position", "uv", "normal"],
            wgpu::VertexStepMode::Vertex,
            vertex_buffer_producer(),
        )
        .unwrap();
        pass.depth_stencil_state = Some(default_depth_stencil_state(
            wgpu::TextureFormat::Depth32Float,
        ));
        pass.set_depth_stencil_attachment(OutputPin::new_typed(
            OutputPinAddress::new(NodeIndex(0)),
            DataType::DEPTH_STENCIL_ATTACHMENT,
        ))
        .unwrap();
        let pass = IrGraph::new().add_node(pass).unwrap();
        assert!(pass.output_pin_named("depth").is_ok());
    }

    /// A fragment stage writing two targets, declared out of location order so
    /// the two can be told apart.
    const MRT_FRAGMENT: &str = r"
struct GBuffer {
    @location(1) normal: vec4f,
    @location(0) albedo: vec4f,
};
@fragment
fn main() -> GBuffer {
    var out: GBuffer;
    out.albedo = vec4f(1.0);
    out.normal = vec4f(0.0);
    return out;
}
";

    fn mrt_pass() -> HirMeshPass {
        let mut pass =
            HirMeshPass::new(PACKED_VERTEX, MRT_FRAGMENT, TextureReads::All(srgb())).unwrap();
        pass.add_vertex_buffer(
            &["position", "uv", "normal"],
            wgpu::VertexStepMode::Vertex,
            vertex_buffer_producer(),
        )
        .unwrap();
        pass
    }

    /// The whole point: the slot a target lands in comes from the shader's
    /// `@location`, so adding them in any order gives the same pass. Here
    /// `normal` is added first and must still end up at slot 1, behind `albedo`.
    #[test]
    fn color_targets_land_in_location_order_whatever_order_they_were_added() {
        let mut pass = mrt_pass();
        pass.add_color_target(
            "normal",
            Stored::new(Encoding::Vector4, slots::Format::F16).unwrap(),
            None,
            color_attachment_producer(),
        )
        .unwrap();
        pass.add_color_target(
            "albedo",
            Stored::SRGB_U8_STRAIGHT,
            None,
            color_attachment_producer(),
        )
        .unwrap();

        let value_types: Vec<ValueType> = pass
            .verified_color_order()
            .unwrap()
            .into_iter()
            .map(|index| *pass.color_targets[index].target.image_type().value_type())
            .collect();
        assert_eq!(
            value_types,
            vec![
                ValueType::Color,   // albedo, @location(0)
                ValueType::Vector4, // normal, @location(1)
            ]
        );
        // The output pins follow the same order, so `at(0)` is the albedo image.
        let names: Vec<String> = pass
            .output_pin_specs()
            .into_iter()
            .map(|spec| spec.name)
            .collect();
        assert_eq!(names, vec!["albedo", "normal"]);
    }

    #[test]
    fn a_target_the_fragment_shader_does_not_declare_errs() {
        let error = mrt_pass()
            .add_color_target(
                "albedo_metallic",
                Stored::SRGB_U8_STRAIGHT,
                None,
                color_attachment_producer(),
            )
            .unwrap_err()
            .to_string();
        // The message names what the caller could have written instead.
        assert!(error.contains("albedo"));
        assert!(error.contains("normal"));
    }

    #[test]
    fn feeding_the_same_target_twice_errs() {
        let mut pass = mrt_pass();
        pass.add_color_target(
            "albedo",
            Stored::SRGB_U8_STRAIGHT,
            None,
            color_attachment_producer(),
        )
        .unwrap();
        assert!(
            pass.add_color_target(
                "albedo",
                Stored::SRGB_U8_STRAIGHT,
                None,
                color_attachment_producer(),
            )
            .is_err()
        );
    }

    /// wgpu wants an attachment for every target the pipeline declares, so a
    /// half-fed MRT pass is caught here rather than at draw time.
    #[test]
    fn an_unfed_color_output_errs() {
        let mut pass = mrt_pass();
        pass.add_color_target(
            "albedo",
            Stored::SRGB_U8_STRAIGHT,
            None,
            color_attachment_producer(),
        )
        .unwrap();
        assert!(IrGraph::new().add_node(pass).is_err());
    }

    /// An inline `-> @location(0) vec4f` result has no name in the language, so
    /// the caller's label is free - and names the output pin.
    #[test]
    fn an_unnamed_single_output_takes_the_callers_label() {
        let mut pass =
            HirMeshPass::new(PACKED_VERTEX, BARE_FRAGMENT, TextureReads::All(srgb())).unwrap();
        pass.add_color_target(
            "whatever",
            Stored::SRGB_U8_STRAIGHT,
            None,
            color_attachment_producer(),
        )
        .unwrap();
        let names: Vec<String> = pass
            .output_pin_specs()
            .into_iter()
            .map(|spec| spec.name)
            .collect();
        assert_eq!(names, vec!["whatever"]);
    }

    /// End to end, with every reflected pin wired: the pass codegens, so the
    /// reflected vertex layouts, buffers and bindings all line up. Note no
    /// `vertex_end` is connected - an indexed draw reads the count off the index
    /// buffer at execute, which is what lets per-frame geometry work at all.
    #[test]
    fn a_fully_wired_pass_builds_a_graph_that_codegens() {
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
        let color_attachment = {
            let mut attachment = HirInitialColorAttachment::new(Stored::SRGB_U8_STRAIGHT);
            attachment.size.connect(render_size);
            attachment
                .clear_color
                .connect(graph.add_node(HirConstant::new(ColorValue::BLACK)));
            graph.add_node(attachment).unwrap()
        };

        let mesh_pass = {
            let mut pass = HirMeshPass::new(VERTEX, FRAGMENT, TextureReads::All(srgb())).unwrap();
            pass.add_color_target("out", Stored::SRGB_U8_STRAIGHT, None, color_attachment)
                .unwrap();
            pass.input_pin("t_base_color")
                .unwrap()
                .connect(image)
                .unwrap();
            pass.input_pin("s_base_color")
                .unwrap()
                .connect(sampler)
                .unwrap();
            pass.input_pin("tint")
                .unwrap()
                .connect(graph.add_node(HirConstant::new(Vector4Value(glam::DVec4::ONE))))
                .unwrap();
            pass.input_pin("roughness")
                .unwrap()
                .connect(graph.add_node(HirConstant::new(NumberValue(0.5))))
                .unwrap();
            pass.input_pin("view_proj")
                .unwrap()
                .connect(graph.add_node(HirConstant::new(Matrix4Value(glam::DMat4::IDENTITY))))
                .unwrap();
            // Interleaved, so codegen sees a multi-attribute layout too, and fed
            // by a real buffer HirNode so the whole edge is exercised.
            let vertices = graph.add_node(HirVertexBuffer::new(vec![0.0; 5 * 2], 2));
            pass.add_vertex_buffer(&["position", "uv"], wgpu::VertexStepMode::Vertex, vertices)
                .unwrap();
            pass.set_index_buffer(
                graph.add_node(HirIndexBuffer::new(IndexData::U32(vec![0, 1, 0]))),
            );
            graph.add_node(pass).unwrap()
        };
        graph.set_output(mesh_pass.output_pin_named("out").unwrap());

        assert!(codegen_blocking(&graph).is_ok());
    }

    /// The baked path resolves names as the caller hands over the data, so a typo
    /// errors there rather than at expansion.
    #[test]
    fn feeding_an_undeclared_attribute_errs_at_the_baked_call() {
        let mut graph = IrGraph::new();
        let mut pass = HirMeshPass::new(VERTEX, FRAGMENT, TextureReads::All(srgb())).unwrap();
        assert!(
            pass.add_baked_vertex_buffer(
                &mut graph,
                &["postion"],
                wgpu::VertexStepMode::Vertex,
                vec![0.0; 9],
            )
            .is_err()
        );
    }

    /// The shader's declared attribute widths are the contract baked data must
    /// meet: 11 floats is not a whole number of `vec3 + vec2` elements. This is
    /// the only place that check lives, now that the count travels with the
    /// buffer rather than being agreed at expansion.
    #[test]
    fn baked_data_the_attributes_do_not_divide_errs() {
        let mut graph = IrGraph::new();
        let mut pass = HirMeshPass::new(VERTEX, FRAGMENT, TextureReads::All(srgb())).unwrap();
        assert!(
            pass.add_baked_vertex_buffer(
                &mut graph,
                &["position", "uv"],
                wgpu::VertexStepMode::Vertex,
                vec![0.0; 11],
            )
            .is_err()
        );
    }

    /// The count each buffer carries is derived from the reflected widths, not
    /// from the caller: 15 floats of interleaved `vec3 + vec2` is 3 elements, and
    /// 9 floats of `vec3` is 3 too.
    #[test]
    fn a_baked_buffer_carries_its_reflected_element_count() {
        let mut graph = IrGraph::new();
        let mut pass =
            HirMeshPass::new(PACKED_VERTEX, BARE_FRAGMENT, TextureReads::All(srgb())).unwrap();
        pass.add_baked_vertex_buffer(
            &mut graph,
            &["position", "uv"],
            wgpu::VertexStepMode::Vertex,
            vec![0.0; 15],
        )
        .unwrap();
        pass.add_baked_vertex_buffer(
            &mut graph,
            &["normal"],
            wgpu::VertexStepMode::Vertex,
            vec![0.0; 9],
        )
        .unwrap();
        let attachment = {
            let mut attachment = HirInitialColorAttachment::new(Stored::SRGB_U8_STRAIGHT);
            attachment.size.connect(graph.test_render_size_parameter());
            attachment
                .clear_color
                .connect(graph.add_node(HirConstant::new(ColorValue::BLACK)));
            graph.add_node(attachment).unwrap()
        };
        pass.add_color_target("out", Stored::SRGB_U8_STRAIGHT, None, attachment)
            .unwrap();
        let pass = graph.add_node(pass).unwrap();
        graph.set_output(pass.output_pin_named("out").unwrap());

        let executable = codegen_blocking(&graph).unwrap();
        let function = executable.entry_function();
        let counts: Vec<u32> = function
            .code
            .operations
            .iter()
            .filter_map(|op| match op {
                Operation::VertexBuffer(vertex_buffer) => Some(vertex_buffer.element_count),
                _ => None,
            })
            .collect();
        assert_eq!(counts, vec![3, 3]);
    }

    /// A pass with `position` fed but `uv` still missing.
    fn drawable_pass() -> HirMeshPass {
        let mut pass = HirMeshPass::new(VERTEX, FRAGMENT, TextureReads::All(srgb())).unwrap();
        pass.add_vertex_buffer(
            &["position"],
            wgpu::VertexStepMode::Vertex,
            vertex_buffer_producer(),
        )
        .unwrap();
        pass
    }

    /// Every attribute fed, so expansion reaches the checks a test is actually
    /// after - but nothing to render into yet.
    fn fully_fed_pass_without_color_target() -> HirMeshPass {
        let mut pass = drawable_pass();
        pass.add_vertex_buffer(
            &["uv"],
            wgpu::VertexStepMode::Vertex,
            vertex_buffer_producer(),
        )
        .unwrap();
        pass
    }

    /// The same, with a color target attached.
    fn fully_fed_pass() -> HirMeshPass {
        let mut pass = fully_fed_pass_without_color_target();
        pass.add_color_target(
            "out",
            Stored::SRGB_U8_STRAIGHT,
            None,
            color_attachment_producer(),
        )
        .unwrap();
        pass
    }
}
