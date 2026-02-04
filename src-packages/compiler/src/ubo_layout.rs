use runtime::runtime_desc::UboLayoutDesc;

pub fn ubo_layout(module: &naga::Module) -> UboLayoutDesc {
    let mut offsets = vec![];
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

    UboLayoutDesc { size, offsets }
}
