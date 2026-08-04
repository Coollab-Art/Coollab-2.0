use crate::BindGroupLayouts;
use crate::glsl::{reflect_bind_group_layouts, reflect_ubo_layout_of_binding};
use compiler_backend::ir::{self, *};
use runtime::operations::prelude::{
    DataType, DtyColorAttachment, DtyImage, DtyImageSize, ShaderStage,
};
use runtime::operations::wgpu;
use std::collections::{HashMap, HashSet};
use utils::Result;
use values::prelude::UintValue;

/// The vertex stage every `CfnFullscreenPass` pairs its fragment with. Draws one
/// oversized bufferless triangle covering the viewport, handing the fragment
/// `@location(0) uv: vec2f` spanning `[0, 1]` across the visible area, Y already
/// flipped to wgpu convention (0 at the top). A fragment that only needs
/// `@builtin(position)` can ignore it (an unconsumed inter-stage output is
/// legal - wgpu validates only the consuming stage's inputs).
const FULLSCREEN_VERTEX_WGSL: &str = r"
struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) uv: vec2f,
};

@vertex
fn main(@builtin(vertex_index) in_vertex_index: u32) -> VertexOutput {
    var out: VertexOutput;
    let x = f32(1 - i32(in_vertex_index)) * 4.0;
    let y = f32(i32(in_vertex_index & 1u) * 2 - 1) * 4.0;
    out.clip_position = vec4f(x, y, 0.0, 1.0);
    out.uv = vec2f(x * 0.5 + 0.5, 1.0 - (y * 0.5 + 0.5));
    return out;
}
";

/// A whole fullscreen pass from just a fragment shader, as a `Cfn` node: a
/// blackbox with named, typed pins that appends its IR nodes into the caller's
/// graph (`add_to_graph`), rendering with the built-in bufferless-triangle
/// vertex stage into the connected color attachment. The required pins are
/// `pub` typed fields to connect directly; `new` reflects the fragment's entire
/// bind-group interface into one flat, name-addressed pin per shader entry - a
/// texture, a sampler, or an individual uniform-buffer field - reached through
/// the inherited `DataNode::input_pin(name)`, exactly like an `Irn*` node's pins:
///
/// ```ignore
/// let mut pass = CfnFullscreenPass::new(FRAGMENT_WGSL, wgpu::TextureFormat::Rgba8Unorm)?;
/// pass.render_size.connect(render_size);
/// pass.color_attachment.connect(initial_color_attachment(...));
/// pass.input_pin("t_diffuse")?.connect(image)?; // a texture binding
/// pass.input_pin("brightness")?.connect(value)?; // a UBO field
/// let color = pass.add_to_graph(&mut graph)?;
/// ```
pub struct CfnFullscreenPass {
    pub label: Option<String>,
    /// The pipeline's color target format - must match the connected
    /// attachment's image format, which is why `new` requires it: the caller
    /// decides both together, and this node can't validate the match itself.
    color_format: wgpu::TextureFormat,
    pub render_size: InputPin<DtyImageSize>,
    /// The target. `initial_color_attachment` covers "fresh image, cleared";
    /// wire an `IrnColorAttachment` by hand to load or reuse an image.
    pub color_attachment: InputPin<DtyColorAttachment>,
    /// One flat, name-addressed pin per shader entry, built by `new` from the
    /// reflected interface - callers go through the inherited `input_pin(name)`.
    /// Each carries its pin plus where the pin lands - a texture/sampler
    /// binding, or a field of a uniform buffer.
    pub(crate) inputs: Vec<ShaderInput>,
    fragment_wgsl: String,
    /// Reflected across the built-in vertex + the fragment, group-index dense.
    bind_group_layouts: Vec<ir::BindGroupLayout>,
    /// One per uniform-buffer binding; `add_to_graph` builds each into an
    /// `IrnUniformBuffer` holding that buffer's field pins.
    ubos: Vec<UboBinding>,
}

pub(crate) struct ShaderInput {
    pub(crate) pin: InputPin<TypedAtConstruction>,
    target: InputTarget,
}

enum InputTarget {
    /// The pin's producer fills the shader binding `binding_name` in `group`
    /// directly (a texture or sampler).
    Binding { group: u32, binding_name: String },
    /// The pin is a field of the uniform buffer bound as `binding_name` in
    /// `group`; it moves wholesale into that buffer's `IrnUniformBuffer`.
    UboField { group: u32, binding_name: String },
}

struct UboBinding {
    group: u32,
    binding_name: String,
    layout: UboLayout,
}

impl CfnFullscreenPass {
    /// Reflects `fragment_wgsl`'s whole bind-group interface into named pins:
    /// one per texture binding (`DtyImage`, or depth for `texture_depth_2d`),
    /// sampler binding, and uniform-buffer *field* (typed by the reflected
    /// type). Errs on a duplicate input name (e.g. a UBO field shadowing a
    /// binding), which would make `input_pin` lookups ambiguous.
    pub fn new(fragment_wgsl: &str, color_format: wgpu::TextureFormat) -> Result<Self> {
        let fragment_module = naga::front::wgsl::parse_str(fragment_wgsl)
            .map_err(|error| format!("the fragment shader does not compile: {error}"))?;
        let vertex_module = naga::front::wgsl::parse_str(FULLSCREEN_VERTEX_WGSL)
            .map_err(|error| format!("the fullscreen vertex shader does not compile: {error}"))?;
        let bind_group_layouts = reflect_bind_group_layouts(&[
            (&vertex_module, wgpu::ShaderStages::VERTEX),
            (&fragment_module, wgpu::ShaderStages::FRAGMENT),
        ])?;

        let mut inputs = Vec::new();
        let mut ubos = Vec::new();
        for (group, layout) in bind_group_layouts.iter().enumerate() {
            let group = group as u32;
            for entry in &layout.entries {
                match entry.entry.ty {
                    wgpu::BindingType::Buffer { .. } => {
                        let ubo_layout =
                            reflect_ubo_layout_of_binding(&fragment_module, &entry.name)?;
                        for field in &ubo_layout.fields {
                            inputs.push(ShaderInput {
                                pin: InputPin::new_typed(field.name.clone(), field.data_type),
                                target: InputTarget::UboField {
                                    group,
                                    binding_name: entry.name.clone(),
                                },
                            });
                        }
                        ubos.push(UboBinding {
                            group,
                            binding_name: entry.name.clone(),
                            layout: ubo_layout,
                        });
                    }
                    wgpu::BindingType::Texture { sample_type, .. } => {
                        let data_type = match sample_type {
                            wgpu::TextureSampleType::Depth => DataType::Depth,
                            _ => DataType::Image,
                        };
                        inputs.push(ShaderInput {
                            pin: InputPin::new_typed(entry.name.clone(), data_type),
                            target: InputTarget::Binding {
                                group,
                                binding_name: entry.name.clone(),
                            },
                        });
                    }
                    wgpu::BindingType::Sampler(_) => {
                        inputs.push(ShaderInput {
                            pin: InputPin::new_typed(entry.name.clone(), DataType::Sampler),
                            target: InputTarget::Binding {
                                group,
                                binding_name: entry.name.clone(),
                            },
                        });
                    }
                    ref other => {
                        return Err(format!(
                            "unsupported binding type for shader input '{}': {other:?}",
                            entry.name
                        )
                        .into());
                    }
                }
            }
        }

        verify_input_names_are_unique(&inputs)?;

        Ok(Self {
            label: None,
            color_format,
            render_size: InputPin::new("render_size"),
            color_attachment: InputPin::new("color_attachment"),
            inputs,
            fragment_wgsl: fragment_wgsl.to_owned(),
            bind_group_layouts,
            ubos,
        })
    }

    /// Appends the pass's IR nodes (shader modules, layouts, bind groups, UBOs,
    /// pipeline, render pass) into `graph`, returning the rendered image. All
    /// pins must be connected first: the shader-input producers are forwarded
    /// into the bind groups here, the UBO field pins move into their
    /// `IrnUniformBuffer`, and `render_size` moves into the render pass.
    pub fn add_to_graph(self, graph: &mut IrnGraph) -> Result<OutputPin<DtyImage>> {
        let label_prefix = self
            .label
            .as_deref()
            .unwrap_or("Fullscreen Pass")
            .to_owned();

        // Sort each shader input to where it lands: a direct binding forwards
        // its producer into its group's bind-group entries; a UBO field pin is
        // collected to move into its buffer node below.
        let mut entries_per_group: Vec<Vec<(String, OutputPin<TypedAtConstruction>)>> =
            vec![Vec::new(); self.bind_group_layouts.len()];
        let mut ubo_field_pins: HashMap<(u32, String), Vec<InputPin<TypedAtConstruction>>> =
            HashMap::new();
        for input in self.inputs {
            match input.target {
                InputTarget::Binding {
                    group,
                    binding_name,
                } => {
                    let producer = input.pin.producer().ok_or_else(|| {
                        format!(
                            "the '{}' input is unplugged - connect it before add_to_graph",
                            input.pin.name
                        )
                    })?;
                    entries_per_group[group as usize].push((binding_name, producer));
                }
                InputTarget::UboField {
                    group,
                    binding_name,
                } => {
                    ubo_field_pins
                        .entry((group, binding_name))
                        .or_default()
                        .push(input.pin);
                }
            }
        }
        for ubo in self.ubos {
            let field_pins = ubo_field_pins
                .remove(&(ubo.group, ubo.binding_name.clone()))
                .unwrap_or_default();
            let uniform_buffer = {
                let mut uniform_buffer = IrnUniformBuffer::new(ubo.layout);
                uniform_buffer.label = Some(format!("{label_prefix} {}", ubo.binding_name));
                // The Cfn pins were built from the same reflected layout, in
                // field order - move them in wholesale, connections included.
                uniform_buffer.uniforms = field_pins;
                graph.add_node(uniform_buffer)
            };
            entries_per_group[ubo.group as usize].push((
                ubo.binding_name,
                uniform_buffer.output_pin().into_output_pin(),
            ));
        }

        let mut layouts =
            BindGroupLayouts::add_to_graph(graph, self.bind_group_layouts, &label_prefix);

        let pipeline = {
            let mut pipeline = IrnRenderPipeline::new();
            pipeline.color_targets = vec![self.color_format.into()];
            pipeline
                .vertex_shader
                .connect(graph.add_node(IrnShaderModule::wgsl(
                    FULLSCREEN_VERTEX_WGSL,
                    ShaderStage::Vertex,
                )));
            pipeline
                .fragment_shader
                .connect(graph.add_node(IrnShaderModule::wgsl(
                    self.fragment_wgsl,
                    ShaderStage::Fragment,
                )));
            layouts.connect_to_pipeline(&mut pipeline);
            graph.add_node(pipeline)
        };

        let mut render_pass = IrnRenderPass::new();
        render_pass.label = self.label;
        render_pass.pipeline.connect(pipeline);
        render_pass.render_size = self.render_size;
        let color_attachment = self
            .color_attachment
            .producer()
            .ok_or("the 'color_attachment' pin is unplugged - connect it before add_to_graph")?;
        render_pass.add_color_attachment("color", color_attachment);
        // Bufferless: three vertices, no vertex or index buffer.
        render_pass
            .vertex_end
            .connect(graph.add_node_constant(UintValue(3)));
        for (group_index, entries) in entries_per_group.into_iter().enumerate() {
            if entries.is_empty() {
                continue; // An empty group has no layout node and needs no bind group.
            }
            let bind_group = layouts.build_bind_group(
                graph,
                group_index as u32,
                Some(format!("{label_prefix} bind group {group_index}")),
                entries,
            )?;
            render_pass.add_bind_group(group_index as u32, bind_group);
        }
        layouts.verify_all_bind_groups_created()?;

        let render_pass = graph.add_node(render_pass);
        render_pass
            .output_pin_named("color")?
            .try_typed::<DtyImage>()
    }
}

impl DataNode for CfnFullscreenPass {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        let mut pins: Vec<&dyn InputPinView> = vec![&self.render_size, &self.color_attachment];
        pins.extend(
            self.inputs
                .iter()
                .map(|input| &input.pin as &dyn InputPinView),
        );
        pins
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        let mut pins: Vec<&mut dyn InputPinView> =
            vec![&mut self.render_size, &mut self.color_attachment];
        pins.extend(
            self.inputs
                .iter_mut()
                .map(|input| &mut input.pin as &mut dyn InputPinView),
        );
        pins
    }
    fn output_pins(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("color", DataType::Image)]
    }
}

/// Binding names are shader globals (unique), but UBO *field* names live in a
/// separate namespace - a global `t_diffuse` and a struct member
/// `Params.t_diffuse` are both legal WGSL and would collide once flattened, so
/// one would silently shadow the other in `input_pin` lookups.
fn verify_input_names_are_unique(inputs: &[ShaderInput]) -> Result<()> {
    let mut seen = HashSet::from(["render_size", "color_attachment"]);
    for input in inputs {
        if !seen.insert(input.pin.name.as_str()) {
            return Err(format!(
                "duplicate shader input name '{}' (a uniform field colliding with a binding, or with a Cfn pin name) - rename it in the shader",
                input.pin.name
            )
            .into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::initial_color_attachment;
    use runtime::operations::prelude::{MipmapMode, SamplerFilter};
    use values::prelude::{ColorValue, FloatValue, PathValue, Vec4Value};

    const FRAGMENT_WITH_UBO: &str = r"
struct Params { brightness: f32, tint: vec4f };
@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var t_diffuse: texture_2d<f32>;
@group(0) @binding(2) var s_diffuse: sampler;

@fragment
fn main(@location(0) uv: vec2f) -> @location(0) vec4f {
    return textureSample(t_diffuse, s_diffuse, uv) * params.tint * params.brightness;
}
";

    /// The whole reflected interface flattens to one name-addressed pin set:
    /// bindings by their global name, UBO members by their field name, each
    /// typed from the shader.
    #[test]
    fn reflects_bindings_and_ubo_fields_into_typed_pins() {
        let pass = CfnFullscreenPass::new(FRAGMENT_WITH_UBO, wgpu::TextureFormat::Rgba8Unorm).unwrap();
        let names_and_types: Vec<(&str, DataType)> = pass
            .input_pins()
            .iter()
            .map(|pin| (pin.name(), pin.data_type()))
            .collect();
        assert_eq!(
            names_and_types,
            vec![
                ("render_size", DataType::ImageSize),
                ("color_attachment", DataType::ColorAttachment),
                ("brightness", DataType::Float),
                ("tint", DataType::Vec4),
                ("t_diffuse", DataType::Image),
                ("s_diffuse", DataType::Sampler),
            ]
        );
    }

    #[test]
    fn input_pin_with_an_undeclared_name_errs() {
        let mut pass = CfnFullscreenPass::new(FRAGMENT_WITH_UBO, wgpu::TextureFormat::Rgba8Unorm).unwrap();
        assert!(pass.input_pin("undeclared").is_err());
    }

    /// A wrongly-typed producer fails at connect time (the pin's standard
    /// `DataType` check), not at codegen.
    #[test]
    fn wrongly_typed_producer_errs_at_connect_time() {
        let mut pass = CfnFullscreenPass::new(FRAGMENT_WITH_UBO, wgpu::TextureFormat::Rgba8Unorm).unwrap();
        let image_producer =
            OutputPin::new_typed(OutputPinAddress::new(NodeIndex(0)), DataType::Image);
        assert!(
            pass.input_pin("s_diffuse")
                .unwrap()
                .connect(image_producer)
                .is_err()
        );
    }

    /// A UBO field named like a binding would silently shadow it in the flat
    /// namespace, so `new` refuses it.
    #[test]
    fn ubo_field_colliding_with_a_binding_name_errs() {
        assert!(
            CfnFullscreenPass::new(
                r"
struct Params { t_diffuse: f32 };
@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var t_diffuse: texture_2d<f32>;

@fragment
fn main() -> @location(0) vec4f { return vec4f(params.t_diffuse); }
",
                wgpu::TextureFormat::Rgba8Unorm,
            )
            .is_err()
        );
    }

    /// The UBO path end-to-end: field pins move into an `IrnUniformBuffer` and
    /// the appended pass codegens.
    #[test]
    fn ubo_fragment_builds_a_graph_that_codegens() {
        let mut graph = IrnGraph::new();

        let image = {
            let mut load = IrnLoadImage::new();
            load.input_pins
                .path
                .connect(graph.add_node_constant(PathValue::new("dummy.png")));
            graph.add_node(load)
        };
        let sampler = {
            let mut sampler = IrnSampler::new();
            let linear = graph.add_node_constant(SamplerFilter::Linear);
            sampler.input_pins.magnification.connect(linear);
            sampler.input_pins.minification.connect(linear);
            sampler
                .input_pins
                .mipmap_mode
                .connect(graph.add_node_constant(MipmapMode::Off));
            graph.add_node(sampler)
        };

        let render_size = graph.add_node(IrnRenderSize);
        let pass = {
            let mut pass = CfnFullscreenPass::new(FRAGMENT_WITH_UBO, wgpu::TextureFormat::Rgba8Unorm).unwrap();
            pass.render_size.connect(render_size);
            pass.color_attachment.connect(initial_color_attachment(
                &mut graph,
                render_size,
                wgpu::TextureFormat::Rgba8Unorm,
                ColorValue::new(0., 0., 0., 0.),
            ));
            pass.input_pin("t_diffuse").unwrap().connect(image).unwrap();
            pass.input_pin("s_diffuse")
                .unwrap()
                .connect(sampler)
                .unwrap();
            pass.input_pin("brightness")
                .unwrap()
                .connect(graph.add_node_constant(FloatValue(0.5)))
                .unwrap();
            pass.input_pin("tint")
                .unwrap()
                .connect(graph.add_node_constant(Vec4Value(glam::Vec4::ONE)))
                .unwrap();
            pass.add_to_graph(&mut graph).unwrap()
        };
        graph.set_output(pass);

        assert!(codegen(&graph.into_node()).is_ok());
    }

    /// An unplugged shader input is caught by `add_to_graph` (its producer is
    /// forwarded there, so it can't wait for codegen).
    #[test]
    fn unplugged_shader_input_errs_at_add_to_graph() {
        let mut graph = IrnGraph::new();
        let render_size = graph.add_node(IrnRenderSize);
        let mut pass = CfnFullscreenPass::new(FRAGMENT_WITH_UBO, wgpu::TextureFormat::Rgba8Unorm).unwrap();
        pass.render_size.connect(render_size);
        pass.color_attachment.connect(initial_color_attachment(
            &mut graph,
            render_size,
            wgpu::TextureFormat::Rgba8Unorm,
            ColorValue::new(0., 0., 0., 0.),
        ));
        assert!(pass.add_to_graph(&mut graph).is_err());
    }
}
