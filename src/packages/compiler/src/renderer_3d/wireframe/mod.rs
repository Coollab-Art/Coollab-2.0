use crate::data_graph::{DataNode, TypedDataNode};
use crate::gpu_helpers::{DtnAllInOneMeshPass, DtnInitialColorAttachment};
use crate::ir::{DtnColorAttachment, DtnConstant, IrGraph};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, OutputPins};
use crate::renderer_3d::model_parsing::MeshData;
use runtime::operations::prelude::{
    DataType, DtyColorAttachment, DtyImage, DtyImageSize, DtyMat4, DtyVec3,
};
use runtime::operations::wgpu;
use utils::Result;
use values::prelude::ColorValue;

const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

const DARK_GREY: ColorValue = ColorValue {
    r: 0.1,
    g: 0.1,
    b: 0.1,
    a: 1.0,
};

/// One line-mode `DtnAllInOneMeshPass` per mesh, each loading the previous pass's
/// color, outputting the final image. No depth buffer - every edge shows through.
#[derive(Debug, Clone, DataNode)]
pub struct DtnWireframeRenderer {
    pub label: Option<String>,
    pub render_size: InputPin<DtyImageSize>,
    pub view_proj: InputPin<DtyMat4>,
    pub eye_pos: InputPin<DtyVec3>,
    meshes: Vec<MeshData>,
}

impl DtnWireframeRenderer {
    pub fn new(meshes: Vec<MeshData>) -> Self {
        Self {
            meshes,
            ..Self::default()
        }
    }

    /// Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("image", DataType::Image)]
    }
}

impl TypedDataNode for DtnWireframeRenderer {
    type Outputs = Result<OutputPin<DtyImage>>;
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<DtyImage>> {
        let render_size = self
            .render_size
            .producer()
            .ok_or("the 'render_size' pin is unplugged")?;
        let view_proj = self
            .view_proj
            .producer()
            .ok_or("the 'view_proj' pin is unplugged")?;
        let eye_pos = self
            .eye_pos
            .producer()
            .ok_or("the 'eye_pos' pin is unplugged")?;

        // Everything the meshes share, configured once and cloned per draw.
        let mut pass_template = DtnAllInOneMeshPass::new(
            include_str!("./vertex.wgsl"),
            include_str!("./fragment.wgsl"),
        )?;
        pass_template.primitive_state = wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            polygon_mode: wgpu::PolygonMode::Line,
            ..Default::default()
        };
        pass_template.render_size.connect(render_size);
        pass_template.input_pin("view_proj")?.connect(view_proj)?;
        pass_template.input_pin("eye_pos")?.connect(eye_pos)?;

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

            pass.add_vertex_buffer(&["position"], wgpu::VertexStepMode::Vertex, mesh.positions)?;
            pass.indices = mesh.indices;

            previous_pass = Some(graph.add_node(pass)?);
        }

        previous_pass
            .ok_or("the model has no mesh to render")?
            .output_pin_named("out")?
            .try_typed::<DtyImage>()
    }
}

fn initial_color_attachment(
    graph: &mut IrGraph,
    render_size: OutputPin<DtyImageSize>,
) -> Result<OutputPin<DtyColorAttachment>> {
    let mut attachment = DtnInitialColorAttachment::new(COLOR_FORMAT);
    attachment.size.connect(render_size);
    attachment
        .clear_color
        .connect(graph.add_node(DtnConstant::new(DARK_GREY)));
    graph.add_node(attachment)
}
