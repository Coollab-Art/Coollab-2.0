use compiler_backend::ir::{IrConstructionCtx, IrnGraph};
use std::path::Path;

pub mod blinn_phong;
pub mod model_parsing;
pub mod pbr_deferred;
pub mod wireframe;

use model_parsing::parse_model;
use pbr_deferred::compile_renderer;

pub fn compile_scene(
    path: &Path,
    ctx: &mut IrConstructionCtx,
) -> Result<compiler_backend::ir::Ir, String> {
    use runtime::operations::prelude::*;
    use values::prelude::*;
    use variables::prelude::*;

    let mut graph = IrnGraph::new();
    let render_size = graph.add_node(compiler_backend::ir::IrnRenderSize);

    // Step 1: parsing the model file into a vec of meshData
    let meshes = parse_model(path)?;

    // Register variables for camera & skybox
    let orbit_id = VariableId("orbit".to_string());
    ctx.register_variable(
        orbit_id.clone(),
        NamedVariable {
            name: "orbit".to_string(),
            value: ValueWithMetadata::Vec3(
                Vec3Value(glam::Vec3::new(1.0, 0.0, 90.0)),
                Vec3Metadata::default(),
            ),
        },
    );
    let target_id = VariableId("target".to_string());
    ctx.register_variable(
        target_id.clone(),
        NamedVariable {
            name: "target".to_string(),
            value: ValueWithMetadata::Vec3(Vec3Value(glam::Vec3::ZERO), Vec3Metadata::default()),
        },
    );
    let render_skybox_id = VariableId("renderSkybox".to_string());
    ctx.register_variable(
        render_skybox_id.clone(),
        NamedVariable {
            name: "renderSkybox".to_string(),
            value: ValueWithMetadata::Bool(BoolValue(true), BoolMetadata::default()),
        },
    );
    let lighting_id = VariableId("lighting".to_string());
    ctx.register_variable(
        lighting_id.clone(),
        NamedVariable {
            name: "lighting".to_string(),
            value: ValueWithMetadata::Path(PathValue::new(""), PathMetadata::default()),
        },
    );

    let orbit = graph.add_variable_node(orbit_id, DataType::Vec3);
    let target = graph.add_variable_node(target_id, DataType::Vec3);

    let camera = graph.add_node(compiler_backend::ir::IrnOrbitCamera::new(
        orbit,
        target,
        render_size.output_pin(),
    ));

    // Step 2: building the render graph
    let pass = compile_renderer(
        &meshes,
        &mut graph,
        render_size,
        camera.view_proj,
        camera.eye_pos,
    )?;
    let pass_node = graph.add_node(pass);

    graph.add_output("image", pass_node.output_pin_named("out").unwrap());
    Ok(ctx.clone().finish(graph))
}
