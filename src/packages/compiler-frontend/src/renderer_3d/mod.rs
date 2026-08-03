use compiler_backend::ir::{IrConstructionCtx, IrnGraph};
use std::path::Path;

pub mod blinn_phong;
pub mod model_parsing;
pub mod pbr_deferred;
pub mod wireframe;

use model_parsing::parse_model;
use wireframe::compile_renderer;

pub fn compile_scene(
    path: &Path,
    _ctx: &mut IrConstructionCtx,
) -> Result<compiler_backend::ir::Ir, String> {
    let mut graph = IrnGraph::new();
    let render_size = graph.add_node(compiler_backend::ir::IrnRenderSize);

    // Step 1: parsing the model file into a vec of meshData
    let meshes = parse_model(path, &mut graph)?;

    // Step 2: building the render graph
    let pass = compile_renderer(&meshes, &mut graph, render_size)?;
    let pass_node = graph.add_node(pass);

    graph.add_output("image", pass_node.output_pin_named("out").unwrap());
    let ctx = IrConstructionCtx::default();
    Ok(ctx.finish(graph))
}
