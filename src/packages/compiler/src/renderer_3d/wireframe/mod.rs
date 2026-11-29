use crate::data_graph::{DataNode, TypedDataNode};
use crate::gpu_helpers::{DtnInitialColorAttachment, DtnMeshPass, TextureReads};
use crate::ir::{DtnColorAttachment, DtnConstant, IrGraph};
use crate::pin::{InputPin, InputPinGroup, OutputPin, OutputPinSpec, OutputPins};
use crate::renderer_3d::connect_eye_pos;
use crate::renderer_3d::model_parsing::MeshData;
use runtime::operations::prelude::{
    DataType, DtyColorAttachment, DtyColorImage, DtyImageSize, DtyMatrix4, DtyPosition3D,
};
use runtime::operations::wgpu;
use slots::Accepts;
use slots::Encoding;
use slots::InheritedRole;
use slots::prelude::ColorValue;
use utils::OptionExt;
use utils::Result;

const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// One line-mode `DtnMeshPass` per mesh, each loading the previous pass's
/// color, outputting the final image. No depth buffer - every edge shows through.
#[derive(Debug, Clone, DataNode)]
pub struct DtnWireframeRenderer {
    pub label: Option<String>,
    #[data_node(inherited_role = InheritedRole::render_size())]
    pub render_size: InputPin<DtyImageSize>,
    pub view_proj: InputPin<DtyMatrix4>,
    // TODO(Slots) a world `Position3D` in its length unit, once the length units are designed (`LengthUnit`): until then a position value holds no encoding to declare.
    #[data_node(accepts = Accepts::Any)]
    pub eye_pos: InputPin<DtyPosition3D>,
    meshes: Vec<MeshData>,
}

impl DtnWireframeRenderer {
    pub fn new(meshes: Vec<MeshData>) -> Self {
        Self {
            meshes,
            ..Self::default()
        }
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("image", DataType::COLOR_IMAGE)]
    }
}

impl TypedDataNode for DtnWireframeRenderer {
    type Outputs = Result<OutputPin<DtyColorImage>>;
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<DtyColorImage>> {
        let render_size = self.render_size.require_producer()?;
        let view_proj = self.view_proj.require_producer()?;
        let eye_pos = self.eye_pos.require_producer()?;

        // Everything the meshes share, configured once and cloned per draw.
        let mut pass_template = DtnMeshPass::new(
            include_str!("./vertex.wgsl"),
            include_str!("./fragment.wgsl"),
            TextureReads::NONE,
        )?;
        pass_template.primitive_state = wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            polygon_mode: wgpu::PolygonMode::Line,
            ..Default::default()
        };
        pass_template.input_pin("view_proj")?.connect(view_proj)?;
        connect_eye_pos(&mut pass_template, eye_pos)?;

        let mut previous_pass: Option<OutputPins> = None;
        for (i, mesh) in self.meshes.into_iter().enumerate() {
            let mut pass = pass_template.clone();
            pass.label = Some(format!("Wireframe {i}"));

            let color_attachment = match &previous_pass {
                Some(previous) => {
                    let mut color = DtnColorAttachment::new();
                    color.image.connect(previous.output_pin_named("out")?)?;
                    graph.add_node(color)
                }
                None => initial_color_attachment(graph, render_size)?,
            };
            pass.add_color_target("out", COLOR_FORMAT.into(), color_attachment)?;

            pass.add_baked_vertex_buffer(
                graph,
                &["position"],
                wgpu::VertexStepMode::Vertex,
                mesh.positions,
            )?;
            if let Some(indices) = mesh.indices {
                pass.set_baked_indices(graph, indices);
            }

            previous_pass = Some(graph.add_node(pass)?);
        }

        previous_pass
            .context("the model has no mesh to render")?
            .output_pin_named("out")?
            .try_typed::<DtyColorImage>()
    }
}

fn initial_color_attachment(
    graph: &mut IrGraph,
    render_size: OutputPin<DtyImageSize>,
) -> Result<OutputPin<DtyColorAttachment>> {
    let mut attachment = DtnInitialColorAttachment::new(Encoding::SRGB_U8_STRAIGHT)?;
    attachment.size.connect(render_size);
    attachment
        .clear_color
        .connect(graph.add_node(DtnConstant::new(ColorValue::TRANSPARENT)));
    graph.add_node(attachment)
}
