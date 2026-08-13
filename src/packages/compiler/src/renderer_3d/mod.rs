use crate::data_graph::{DataGraph, ErasedDataNode};
use crate::ir::{DtnOrbitCamera, DtnRenderSize, DtnVariable};
use crate::pin::OutputPin;
use crate::renderer_3d::pbr_deferred::DtnPbrDeferredRenderer;
use runtime::operations::prelude::DtyVec3;
use std::path::Path;
use utils::Result;
use values::prelude::{ValueWithMetadata, Vec3Metadata, Vec3Value};
use variables::prelude::{NamedVariable, VariableId};

pub mod model_parsing;
pub mod pbr_deferred;
pub mod wireframe;

use model_parsing::parse_model;

/// Compiles a model file into a graph rendering it with an orbit camera the user
/// drives through the `orbit` / `target` blackboard variables.
pub fn compile_scene(path: &Path) -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let render_size = graph.add_node(DtnRenderSize);

    let model_data = parse_model(path)?;

    let camera = {
        let mut camera = DtnOrbitCamera::new();
        // Distance, azimuth, elevation - looking at the model from the side.
        camera.orbit.connect(exposed_vec3(
            &mut graph,
            "orbit",
            glam::Vec3::new(1.0, 0.0, 90.0),
        ));
        camera
            .target
            .connect(exposed_vec3(&mut graph, "target", glam::Vec3::ZERO));
        camera.render_size.connect(render_size);
        graph.add_node(camera)
    };

    let image = {
        let mut renderer = DtnPbrDeferredRenderer::new(model_data);
        renderer.render_size.connect(render_size);
        renderer.view_proj.connect(camera.view_proj);
        renderer.eye_pos.connect(camera.eye_pos);
        graph.add_node(renderer)
    };
    graph.set_output(image);
    Ok(Box::new(graph))
}

/// A `Vec3` variable this graph both declares and reads, so the app can expose
/// it on the blackboard.
fn exposed_vec3(graph: &mut DataGraph, name: &str, default: glam::Vec3) -> OutputPin<DtyVec3> {
    graph.add_node(DtnVariable::<DtyVec3>::new(
        VariableId(name.to_owned()),
        NamedVariable {
            name: name.to_owned(),
            value: ValueWithMetadata::Vec3(Vec3Value(default), Vec3Metadata::default()),
        },
    ))
}
