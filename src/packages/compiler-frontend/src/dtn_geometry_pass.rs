use crate::shader_interface::{ShaderInterface, VertexAttribute, reflect_vertex_attributes};
use compiler_backend::ir::{DataNode, *};
use runtime::operations::prelude::{
    DataType, DtyColorAttachment, DtyDepthStencilAttachment, DtyImageSize, DtyUint, ShaderStage,
};
use runtime::operations::wgpu;
use utils::Result;
use values::prelude::UintValue;

/// One draw of one mesh, as a composite node - the vertex-buffer sibling of
/// `DtnFullscreenPass`. `new` reflects both shader stages: the bind-group
/// interface becomes one flat, name-addressed pin per shader entry (a texture, a
/// sampler, or an individual uniform-buffer field, reached through the inherited
/// `DataNode::input_pin(name)`), and the vertex stage's `@location` inputs become
/// the attribute set `add_vertex_buffer` feeds by name. Outputs one image per
/// color target, plus `depth` when the pass depth-tests.
/// ```ignore
/// let mut pass = DtnGeometryPass::new(VERTEX_WGSL, FRAGMENT_WGSL)?;
/// pass.render_size.connect(render_size);
/// pass.add_color_target("out", COLOR_FORMAT, color_attachment);
/// pass.add_vertex_buffer(&["position"], wgpu::VertexStepMode::Vertex, positions)?;
/// pass.input_pin("view_proj")?.connect(view_proj)?; // a UBO field
/// let images = graph.add_node(pass)?;
/// ```
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnGeometryPass {
    pub label: Option<String>,
    /// Defaults to filled triangles, no culling.
    pub primitive_state: wgpu::PrimitiveState,
    /// The format of the buffer connected to `depth_stencil_attachment` - set
    /// both or neither. The node can't read the producer's format, so keeping
    /// them equal is the caller's job; `expand_into` only checks they agree on
    /// presence. `None` means the pass doesn't depth-test at all.
    pub depth_format: Option<wgpu::TextureFormat>,
    pub render_size: InputPin<DtyImageSize>,
    /// Appended by `add_color_target` alongside `color_targets`; each
    /// attachment's name becomes the matching output pin's name.
    pub(crate) color_attachments: Vec<InputPin<DtyColorAttachment>>,
    pub(crate) depth_stencil_attachment: Option<InputPin<DtyDepthStencilAttachment>>,
    /// One flat, name-addressed pin per shader entry, built by `new` from the
    /// reflected interface - callers go through the inherited `input_pin(name)`.
    pub(crate) inputs: Vec<InputPin<TypedAtConstruction>>,
    /// The drawn range. All four absent by default, and the pass then draws
    /// every vertex and instance its buffers hold; connect one to draw a
    /// sub-range, or to animate it from a variable.
    pub(crate) vertex_start: Option<InputPin<DtyUint>>,
    pub(crate) vertex_end: Option<InputPin<DtyUint>>,
    pub(crate) instance_start: Option<InputPin<DtyUint>>,
    pub(crate) instance_end: Option<InputPin<DtyUint>>,
    pub indices: Option<Vec<u32>>,
    vertex_wgsl: String,
    fragment_wgsl: String,
    interface: ShaderInterface,
    /// The vertex stage's `@location` inputs, in location order.
    vertex_attributes: Vec<VertexAttribute>,
    /// In `add_vertex_buffer` order, which is the slot each buffer binds at: the
    /// pipeline's layouts and the pass's buffers are both built from this one
    /// list, so the two cannot fall out of step.
    vertex_buffers: Vec<VertexBufferSpec>,
    /// Parallel to `color_attachments`.
    color_targets: Vec<wgpu::ColorTargetState>,
}

#[derive(Debug, Clone)]
struct VertexBufferSpec {
    /// Indices into `vertex_attributes`.
    attributes: Vec<usize>,
    step_mode: wgpu::VertexStepMode,
    data: Vec<f32>,
}

impl DtnGeometryPass {
    /// Reflects both stages into the pass's pins - see the type's docs. Errs if
    /// either shader doesn't compile, if the vertex stage declares an input this
    /// can't feed from a float buffer, or if two shader entries flatten to the
    /// same pin name.
    ///
    /// Reflection happens here, so a renderer drawing many meshes configures one
    /// pass and `clone`s it per draw rather than calling `new` in the loop.
    pub fn new(vertex_wgsl: &str, fragment_wgsl: &str) -> Result<Self> {
        let vertex_module = naga::front::wgsl::parse_str(vertex_wgsl)
            .map_err(|error| format!("the vertex shader does not compile: {error}"))?;
        let fragment_module = naga::front::wgsl::parse_str(fragment_wgsl)
            .map_err(|error| format!("the fragment shader does not compile: {error}"))?;
        let (interface, inputs) = ShaderInterface::reflect(
            &[
                (&vertex_module, wgpu::ShaderStages::VERTEX),
                (&fragment_module, wgpu::ShaderStages::FRAGMENT),
            ],
            Self::DECLARED_PIN_NAMES,
        )?;

        Ok(dtn_geometry_pass_with_pins!({
            label: None,
            primitive_state: wgpu::PrimitiveState::default(),
            depth_format: None,
            color_attachments: Vec::new(),
            inputs,
            indices: None,
            vertex_wgsl: vertex_wgsl.to_owned(),
            fragment_wgsl: fragment_wgsl.to_owned(),
            interface,
            vertex_attributes: reflect_vertex_attributes(&vertex_module)?,
            vertex_buffers: Vec::new(),
            color_targets: Vec::new(),
        }))
    }

    /// Add one color target: the pipeline's format for it and the attachment to
    /// render into, in one call so the two can never disagree.
    /// `name` also names the matching output pin (select it later with `output_pin_named(name)`).
    pub fn add_color_target<P: ConnectInto<DtyColorAttachment>>(
        &mut self,
        name: impl Into<String>,
        format: wgpu::TextureFormat,
        producer: P,
    ) -> P::Output {
        let (pin, result) = connected_pin(name, producer);
        self.color_attachments.push(pin);
        self.color_targets.push(format.into());
        result
    }

    /// Feed one vertex buffer, holding `attributes` interleaved in the order
    /// given - a single name for the common one-attribute-per-buffer case.
    /// Offsets and stride are derived from the attributes' reflected component
    /// counts.
    ///
    /// Errs on an empty list, an attribute the shader doesn't declare, or one
    /// already fed by another buffer.
    pub fn add_vertex_buffer(
        &mut self,
        attributes: &[&str],
        step_mode: wgpu::VertexStepMode,
        data: Vec<f32>,
    ) -> Result<()> {
        if attributes.is_empty() {
            return Err("a vertex buffer must hold at least one attribute".into());
        }
        let attributes = attributes
            .iter()
            .map(|name| {
                let index = self
                    .vertex_attributes
                    .iter()
                    .position(|declared| declared.name == *name)
                    .ok_or_else(|| format!("the vertex shader declares no '{name}' input"))?;
                if self
                    .vertex_buffers
                    .iter()
                    .any(|buffer| buffer.attributes.contains(&index))
                {
                    return Err(format!(
                        "the '{name}' vertex attribute is already fed by another buffer"
                    )
                    .into());
                }
                Ok(index)
            })
            .collect::<Result<Vec<_>>>()?;

        self.vertex_buffers.push(VertexBufferSpec {
            attributes,
            step_mode,
            data,
        });
        Ok(())
    }

    /// Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        let mut pins: Vec<OutputPinSpec> = self
            .color_attachments
            .iter()
            .map(|pin| OutputPinSpec::new(pin.name.clone(), DataType::Image))
            .collect();
        if self.depth_stencil_attachment.is_some() {
            pins.push(OutputPinSpec::new("depth", DataType::Depth));
        }
        pins
    }
}

impl TypedDataNode for DtnGeometryPass {
    type Outputs = Result<OutputPins>;
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPins> {
        let label_prefix = self.label.as_deref().unwrap_or("Geometry Pass").to_owned();
        if self.color_attachments.is_empty() {
            return Err("the pass renders into nothing - add a color target".into());
        }
        let depth_stencil_state = match (&self.depth_stencil_attachment, self.depth_format) {
            (Some(_), Some(format)) => Some(default_depth_stencil_state(format)),
            (None, None) => None,
            (Some(_), None) => {
                return Err(
                    "a depth attachment is connected but `depth_format` is unset - the pipeline needs the buffer's format to depth-test".into(),
                );
            }
            (None, Some(_)) => {
                return Err(
                    "`depth_format` is set but no depth attachment is connected - call `set_depth_stencil_attachment`".into(),
                );
            }
        };

        let counts = verify_vertex_buffers(&self.vertex_attributes, &self.vertex_buffers)?;
        let element_count = match &self.indices {
            Some(indices) => indices.len() as u32,
            None => counts.vertices,
        };

        let (layouts, bind_groups) =
            self.interface
                .add_to_graph(graph, self.inputs, &label_prefix)?;

        // TODO(Compiler) a renderer chaining one pass per mesh gets one copy of
        // these per mesh - identical shader modules, layouts and pipeline, since
        // only the buffers and material differ. Deduplicating identical nodes
        // belongs in the optimize phase (it would serve DtnFullscreenPass too),
        // not in a "share your pipeline" knob on this node.
        let pipeline = {
            let mut pipeline = DtnRenderPipeline::new();
            pipeline.label = Some(label_prefix.clone());
            pipeline.primitive = self.primitive_state;
            pipeline.color_targets = self.color_targets;
            pipeline.depth_stencil_state = depth_stencil_state;
            pipeline.vertex_shader.connect(
                graph.add_node(DtnShaderModule::wgsl(self.vertex_wgsl, ShaderStage::Vertex)),
            );
            pipeline
                .fragment_shader
                .connect(graph.add_node(DtnShaderModule::wgsl(
                    self.fragment_wgsl,
                    ShaderStage::Fragment,
                )));
            for buffer in &self.vertex_buffers {
                let layout = graph.add_node(vertex_buffer_layout(&self.vertex_attributes, buffer)?);
                pipeline.add_vertex_buffer_layout(layout);
            }
            layouts.connect_to_pipeline(&mut pipeline);
            graph.add_node(pipeline)
        };

        let render_pass = {
            let mut render_pass = DtnRenderPass::new();
            render_pass.label = self.label;
            render_pass.pipeline.connect(pipeline);
            render_pass.render_size = self.render_size;
            for pin in self.color_attachments {
                let producer = pin.producer().ok_or_else(|| {
                    format!(
                        "the '{}' color attachment is unplugged - connect it before expanding the pass",
                        pin.name
                    )
                })?;
                render_pass.add_color_attachment(pin.name, producer);
            }
            if let Some(pin) = self.depth_stencil_attachment {
                let producer = pin.producer().ok_or(
                    "the depth attachment is unplugged - connect it before expanding the pass",
                )?;
                render_pass.set_depth_stencil_attachment(producer);
            }
            for bind_group in bind_groups {
                render_pass.add_bind_group(bind_group);
            }
            // Same list the layouts came from, so the Nth buffer binds the slot
            // the Nth layout describes.
            for buffer in self.vertex_buffers {
                let mut vertex_buffer = DtnVertexBuffer::new();
                vertex_buffer.label = Some(attribute_names(&self.vertex_attributes, &buffer));
                vertex_buffer.data = buffer.data;
                let vertex_buffer = graph.add_node(vertex_buffer);
                render_pass.add_vertex_buffer(vertex_buffer);
            }
            if let Some(indices) = self.indices {
                let mut index_buffer = DtnIndexBuffer::new();
                index_buffer.label = Some(label_prefix);
                index_buffer.data = indices;
                render_pass.set_index_buffer(graph.add_node(index_buffer));
            }

            if let Some(pin) = self.vertex_start {
                render_pass.set_vertex_start(required_producer(pin, "vertex_start")?);
            }
            render_pass.vertex_end.connect(match self.vertex_end {
                Some(pin) => required_producer(pin, "vertex_end")?,
                None => graph.add_node(DtnConstant::new(UintValue(element_count))),
            });
            if let Some(pin) = self.instance_start {
                render_pass.set_instance_start(required_producer(pin, "instance_start")?);
            }
            match (self.instance_end, counts.instances) {
                (Some(pin), _) => {
                    render_pass.set_instance_end(required_producer(pin, "instance_end")?);
                }
                (None, Some(instances)) => {
                    render_pass
                        .set_instance_end(graph.add_node(DtnConstant::new(UintValue(instances))));
                }
                // No instanced buffer and no override: leave it absent, and the
                // pass draws its single implicit instance.
                (None, None) => {}
            }

            graph.add_node(render_pass)
        };
        Ok(render_pass)
    }
}

/// The producer wired into an optional draw-range pin. Absent (`None`) is how the
/// caller says "draw everything", so a pin that exists and is unplugged is a
/// forgotten connection rather than a default (`guidelines/ir-architecture.md`).
fn required_producer(pin: InputPin<DtyUint>, name: &str) -> Result<OutputPin<DtyUint>> {
    pin.producer().ok_or_else(|| {
        format!("the '{name}' pin was added but left unplugged - connect it, or drop it to draw everything").into()
    })
}

/// How much the buffers say there is to draw: the count every per-vertex buffer
/// agrees on, and the one every per-instance buffer agrees on (absent when the
/// shader has no instanced attribute).
struct DrawCounts {
    vertices: u32,
    instances: Option<u32>,
}

/// Checks each attribute is fed exactly once and that the buffers agree, within
/// each step mode, on how many elements they hold. The two step modes are
/// independent - 3 vertices and 5 instances is a normal instanced draw.
fn verify_vertex_buffers(
    attributes: &[VertexAttribute],
    buffers: &[VertexBufferSpec],
) -> Result<DrawCounts> {
    // TODO(Compiler) a vertex stage that generates its geometry from
    // @builtin(vertex_index) alone is bufferless without being fullscreen, and is
    // inexpressible today. Supporting it means dropping this check and requiring
    // `vertex_end`, since with no attribute there is no count to derive.
    if attributes.is_empty() {
        return Err(
            "the vertex shader declares no @location input, so this pass has no buffer to feed - use DtnFullscreenPass if you wanted its built-in fullscreen triangle".into(),
        );
    }
    for (index, attribute) in attributes.iter().enumerate() {
        if !buffers
            .iter()
            .any(|buffer| buffer.attributes.contains(&index))
        {
            return Err(format!(
                "the '{}' vertex attribute was not fed - every @location the vertex shader declares needs a buffer (pass zeros if the model has none)",
                attribute.name
            )
            .into());
        }
    }

    let mut vertices = None;
    let mut instances = None;
    for buffer in buffers {
        let floats_per_element: usize = buffer
            .attributes
            .iter()
            .map(|index| attributes[*index].components)
            .sum();
        if buffer.data.len() % floats_per_element != 0 {
            return Err(format!(
                "the '{}' vertex buffer holds {} floats, which its {floats_per_element} per element do not divide",
                attribute_names(attributes, buffer),
                buffer.data.len()
            )
            .into());
        }
        let count = (buffer.data.len() / floats_per_element) as u32;
        let agreed = match buffer.step_mode {
            wgpu::VertexStepMode::Vertex => &mut vertices,
            wgpu::VertexStepMode::Instance => &mut instances,
        };
        match agreed {
            None => *agreed = Some(count),
            Some(expected) if *expected != count => {
                return Err(format!(
                    "the '{}' vertex buffer covers {count} elements, but another {:?}-step buffer covers {expected}",
                    attribute_names(attributes, buffer),
                    buffer.step_mode
                )
                .into());
            }
            Some(_) => {}
        }
    }

    Ok(DrawCounts {
        vertices: vertices
            .ok_or("the pass has no per-vertex buffer - it would draw no vertices")?,
        instances,
    })
}

/// One layout per buffer, its attributes tightly packed in the order given.
///
/// Tight packing is legal even with a `vec3` in the mix: vertex buffers are
/// **not** std140, where a `vec3` pads to 16. wgpu only requires the stride to
/// be a multiple of `VERTEX_ALIGNMENT` (4) and each offset a multiple of
/// `format.size().min(4)` - which is 4 for every `Float32xN`, since even
/// `Float32x3`'s 12 bytes clamp to 4. So `vec3, vec2, vec3` packs at offsets
/// 0, 12, 20 with stride 32, with no padding anywhere.
fn vertex_buffer_layout(
    attributes: &[VertexAttribute],
    buffer: &VertexBufferSpec,
) -> Result<DtnVertexBufferLayout> {
    let mut offset = 0;
    let mut packed = Vec::new();
    for index in &buffer.attributes {
        let attribute = &attributes[*index];
        packed.push(wgpu::VertexAttribute {
            offset,
            shader_location: attribute.shader_location,
            format: attribute.format()?,
        });
        offset += (attribute.components * std::mem::size_of::<f32>()) as wgpu::BufferAddress;
    }
    let mut layout = DtnVertexBufferLayout::new(offset, buffer.step_mode, packed);
    layout.label = Some(attribute_names(attributes, buffer));
    Ok(layout)
}

fn attribute_names(attributes: &[VertexAttribute], buffer: &VertexBufferSpec) -> String {
    buffer
        .attributes
        .iter()
        .map(|index| attributes[*index].name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DtnInitialColorAttachment;
    use compiler_backend::ir::{DtnRenderSize, codegen};
    use runtime::operations::prelude::{MipmapMode, SamplerFilter};
    use values::prelude::{ColorValue, FloatValue, Mat4Value, PathValue, Vec4Value};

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

    fn color_attachment_producer() -> OutputPin<TypedAtConstruction> {
        OutputPin::new_typed(
            OutputPinAddress::new(NodeIndex(0)),
            DataType::ColorAttachment,
        )
    }

    /// Both stages flatten into one name-addressed pin set: the fragment UBO's
    /// fields, its bindings, and the vertex UBO's field. Vertex attributes are
    /// deliberately *not* pins - they carry CPU data, fed by `add_vertex_buffer`.
    #[test]
    fn reflects_both_stages_into_typed_pins() {
        let pass = DtnGeometryPass::new(VERTEX, FRAGMENT).unwrap();
        let names_and_types: Vec<(&str, DataType)> = pass
            .input_pins()
            .iter()
            .map(|pin| (pin.name(), pin.data_type()))
            .collect();
        assert_eq!(
            names_and_types,
            vec![
                ("render_size", DataType::ImageSize),
                ("tint", DataType::Vec4),
                ("roughness", DataType::Float),
                ("t_base_color", DataType::Image),
                ("s_base_color", DataType::Sampler),
                ("view_proj", DataType::Mat4),
            ]
        );
    }

    /// A shader entry named like one of the node's own pins would shadow it in the
    /// flat `input_pin` namespace.
    #[test]
    fn a_binding_named_like_a_declared_pin_errs() {
        assert!(
            DtnGeometryPass::new(
                VERTEX,
                r"
@group(0) @binding(0) var render_size: texture_2d<f32>;
@group(0) @binding(1) var s: sampler;

@fragment
fn main() -> @location(0) vec4f {
    return textureSample(render_size, s, vec2f(0.0));
}
",
            )
            .is_err()
        );
    }

    #[test]
    fn feeding_an_undeclared_attribute_errs() {
        let mut pass = DtnGeometryPass::new(VERTEX, FRAGMENT).unwrap();
        assert!(
            pass.add_vertex_buffer(&["tangent"], wgpu::VertexStepMode::Vertex, vec![0.0; 3])
                .is_err()
        );
    }

    #[test]
    fn an_attribute_fed_twice_errs() {
        let mut pass = DtnGeometryPass::new(VERTEX, FRAGMENT).unwrap();
        pass.add_vertex_buffer(&["position"], wgpu::VertexStepMode::Vertex, vec![0.0; 9])
            .unwrap();
        assert!(
            pass.add_vertex_buffer(&["position"], wgpu::VertexStepMode::Vertex, vec![0.0; 9])
                .is_err()
        );
    }

    /// The pipeline demands a buffer at every declared `@location`, and the node
    /// will not invent one - an absent attribute is indistinguishable from a
    /// forgotten one, so the caller decides.
    #[test]
    fn an_unfed_attribute_errs() {
        // `position` is fed by `drawable_pass`, `uv` is not.
        let mut pass = drawable_pass();
        pass.add_color_target(
            "out",
            wgpu::TextureFormat::Rgba8Unorm,
            color_attachment_producer(),
        )
        .unwrap();
        assert!(IrGraph::new().add_node(pass).is_err());
    }

    /// Attributes packed into one buffer share a layout, at offsets derived from
    /// their component counts. `vec3, vec2, vec3` lands at 0, 12, 20 with stride
    /// 32 - **no std140 padding**: a vertex `vec3` is 12 bytes, not 16.
    #[test]
    fn interleaved_attributes_share_one_layout_with_derived_offsets() {
        let mut pass = DtnGeometryPass::new(PACKED_VERTEX, BARE_FRAGMENT).unwrap();
        pass.add_vertex_buffer(
            &["position", "uv", "normal"],
            wgpu::VertexStepMode::Vertex,
            vec![0.0; 8 * 2], // 8 floats per vertex, 2 vertices
        )
        .unwrap();

        let layout =
            vertex_buffer_layout(&pass.vertex_attributes, &pass.vertex_buffers[0]).unwrap();
        assert_eq!(layout.array_stride, 32);
        assert_eq!(
            layout
                .attributes
                .iter()
                .map(|attribute| (attribute.shader_location, attribute.offset))
                .collect::<Vec<_>>(),
            vec![(0, 0), (1, 12), (2, 20)]
        );
    }

    /// The two step modes count independently: a mesh drawn many times has far
    /// more instances than vertices, and neither constrains the other.
    #[test]
    fn per_vertex_and_per_instance_counts_are_independent() {
        let mut pass = DtnGeometryPass::new(INSTANCED_VERTEX, BARE_FRAGMENT).unwrap();
        pass.add_vertex_buffer(&["position"], wgpu::VertexStepMode::Vertex, vec![0.0; 6])
            .unwrap();
        pass.add_vertex_buffer(&["offset"], wgpu::VertexStepMode::Instance, vec![0.0; 10])
            .unwrap();

        let counts = verify_vertex_buffers(&pass.vertex_attributes, &pass.vertex_buffers).unwrap();
        assert_eq!(counts.vertices, 3);
        assert_eq!(counts.instances, Some(5));
    }

    /// Within one step mode they must agree - buffers of different lengths mean
    /// the caller mismatched its data.
    #[test]
    fn disagreeing_counts_within_a_step_mode_err() {
        let mut pass = DtnGeometryPass::new(PACKED_VERTEX, BARE_FRAGMENT).unwrap();
        pass.add_vertex_buffer(&["position"], wgpu::VertexStepMode::Vertex, vec![0.0; 6]) // 2 vertices
            .unwrap();
        pass.add_vertex_buffer(
            &["uv", "normal"],
            wgpu::VertexStepMode::Vertex,
            vec![0.0; 15],
        ) // 3
        .unwrap();
        assert!(verify_vertex_buffers(&pass.vertex_attributes, &pass.vertex_buffers).is_err());
    }

    #[test]
    fn vertex_data_not_divisible_by_the_element_size_errs() {
        let mut pass = DtnGeometryPass::new(PACKED_VERTEX, BARE_FRAGMENT).unwrap();
        pass.add_vertex_buffer(&["position"], wgpu::VertexStepMode::Vertex, vec![0.0; 7])
            .unwrap();
        assert!(verify_vertex_buffers(&pass.vertex_attributes, &pass.vertex_buffers).is_err());
    }

    #[test]
    fn a_pass_with_no_per_vertex_buffer_errs() {
        let mut pass = DtnGeometryPass::new(INSTANCED_VERTEX, BARE_FRAGMENT).unwrap();
        pass.add_vertex_buffer(&["offset"], wgpu::VertexStepMode::Instance, vec![0.0; 6])
            .unwrap();
        // `position` is unfed, so this errors before the count check - but either
        // way the pass must refuse to draw nothing.
        assert!(verify_vertex_buffers(&pass.vertex_attributes, &pass.vertex_buffers).is_err());
    }

    #[test]
    fn a_pass_rendering_into_nothing_errs() {
        let mut pass = DtnGeometryPass::new(VERTEX, FRAGMENT).unwrap();
        pass.add_vertex_buffer(&["position"], wgpu::VertexStepMode::Vertex, vec![0.0; 9])
            .unwrap();
        pass.add_vertex_buffer(&["uv"], wgpu::VertexStepMode::Vertex, vec![0.0; 6])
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
        pass.add_vertex_buffer(&["uv"], wgpu::VertexStepMode::Vertex, vec![0.0; 6])
            .unwrap();
        pass.add_color_target(
            "out",
            wgpu::TextureFormat::Rgba8Unorm,
            color_attachment_producer(),
        )
        .unwrap();
        pass.vertex_end = Some(InputPin::new("vertex_end"));
        assert!(IrGraph::new().add_node(pass).is_err());
    }

    /// A depth attachment and `depth_format` are set together or not at all;
    /// either one alone would mean an invalid pipeline or a silently dropped
    /// depth test.
    #[test]
    fn a_depth_attachment_without_its_format_errs() {
        let mut pass = fully_fed_pass();
        pass.set_depth_stencil_attachment(OutputPin::new_typed(
            OutputPinAddress::new(NodeIndex(0)),
            DataType::DepthStencilAttachment,
        ))
        .unwrap();
        assert!(IrGraph::new().add_node(pass).is_err());
    }

    #[test]
    fn a_depth_format_without_an_attachment_errs() {
        let mut pass = fully_fed_pass();
        pass.depth_format = Some(wgpu::TextureFormat::Depth32Float);
        assert!(IrGraph::new().add_node(pass).is_err());
    }

    /// End to end, with every reflected pin wired: the pass codegens, so the
    /// reflected vertex layouts, buffers and bind groups all line up.
    #[test]
    fn a_fully_wired_pass_builds_a_graph_that_codegens() {
        let mut graph = IrGraph::new();
        let render_size = graph.add_node(DtnRenderSize);

        let image = {
            let mut load = DtnLoadImage::new();
            load.path
                .connect(graph.add_node(DtnConstant::new(PathValue::new("dummy.png"))));
            graph.add_node(load)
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
        let color_attachment = {
            let mut attachment = DtnInitialColorAttachment::new(wgpu::TextureFormat::Rgba8Unorm);
            attachment.size.connect(render_size);
            attachment
                .clear_color
                .connect(graph.add_node(DtnConstant::new(ColorValue::new(0., 0., 0., 1.))));
            graph.add_node(attachment).unwrap()
        };

        let geometry_pass = {
            let mut pass = DtnGeometryPass::new(VERTEX, FRAGMENT).unwrap();
            pass.render_size.connect(render_size);
            pass.add_color_target("out", wgpu::TextureFormat::Rgba8Unorm, color_attachment);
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
                .connect(graph.add_node(DtnConstant::new(Vec4Value(glam::Vec4::ONE))))
                .unwrap();
            pass.input_pin("roughness")
                .unwrap()
                .connect(graph.add_node(DtnConstant::new(FloatValue(0.5))))
                .unwrap();
            pass.input_pin("view_proj")
                .unwrap()
                .connect(graph.add_node(DtnConstant::new(Mat4Value(glam::Mat4::IDENTITY))))
                .unwrap();
            // Interleaved, so codegen sees a multi-attribute layout too.
            pass.add_vertex_buffer(
                &["position", "uv"],
                wgpu::VertexStepMode::Vertex,
                vec![0.0; 5 * 3],
            )
            .unwrap();
            graph.add_node(pass).unwrap()
        };
        graph.set_output(geometry_pass.output_pin_named("out").unwrap());

        assert!(codegen(&graph).is_ok());
    }

    /// A pass with `position` fed but `uv` still missing.
    fn drawable_pass() -> DtnGeometryPass {
        let mut pass = DtnGeometryPass::new(VERTEX, FRAGMENT).unwrap();
        pass.add_vertex_buffer(&["position"], wgpu::VertexStepMode::Vertex, vec![0.0; 9])
            .unwrap();
        pass
    }

    /// Every attribute fed and a color target attached, so expansion reaches the
    /// checks a test is actually after.
    fn fully_fed_pass() -> DtnGeometryPass {
        let mut pass = drawable_pass();
        pass.add_vertex_buffer(&["uv"], wgpu::VertexStepMode::Vertex, vec![0.0; 6])
            .unwrap();
        pass.add_color_target(
            "out",
            wgpu::TextureFormat::Rgba8Unorm,
            color_attachment_producer(),
        )
        .unwrap();
        pass
    }
}
