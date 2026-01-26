use naga::front::glsl;
use runtime_graph::UboLayout;
mod color_spaces;
mod convgraph;

pub fn ubo_layout(glsl_code: &str) -> UboLayout {
    // TODO pass the naga ir instead of the code as string
    let mut offsets = vec![];
    let module = glsl::Frontend::default()
        .parse(
            &glsl::Options {
                stage: naga::ShaderStage::Fragment,
                defines: Default::default(),
            },
            glsl_code,
        )
        .expect("GLSL parse failed");

    let mut size: u32 = 0;

    for ty in module.types.iter() {
        if ty.1.name == Some("UniformBufferObject".to_owned())
            && let naga::ir::TypeInner::Struct { members, span } = &ty.1.inner
        {
            size = *span;
            for member in members {
                offsets.push(member.offset);
            }
        }
    }

    UboLayout { size, offsets }
}
