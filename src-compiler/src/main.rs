use compiler::*;

fn main() {
    println!(
        "{:#?}",
        ubo_layout(
            r#"
    #version 450
    layout(set = 0, binding = 0) uniform UniformBufferObject {
        float delta_time;
        int frame_index;
        vec2 render_size;
    float time;
} ubo;

 void main()
 {
}
"#
        )
    );

    // Validate the module (fills in layout info)
    // let info = Validator::new(naga::valid::ValidationFlags::all(), Capabilities::empty())
    //     .validate(&module)
    //     .expect("Validation failed");

    // Inspect global variables
    // for (handle, var) in module.global_variables.iter() {
    //     if let naga::TypeInner::Struct { members, .. } = &module.types[var.ty].inner {
    //         println!(
    //             "UBO `{}` total size: {}",
    //             var.name.unwrap_or("ubo".to_owned()),
    //             info.types[var.ty].span
    //         );
    //         for member in members {
    //             let name = member.name.as_deref().unwrap_or("unnamed");
    //             let offset = info.types[member.ty].span; // member offset in bytes
    //             println!(
    //                 "  member `{}` offset={} size={}",
    //                 name, member.offset, member.ty
    //             );
    //         }
    //     }
    // }
}
