//! Reflects a shader module's declared globals - the shader is the source of
//! truth for its interface. Two outputs: the bind-group layouts
//! (`reflect_bind_group_layouts`) and a uniform block's std140 field/offset
//! layout (`reflect_ubo_layout`). See `110-Bind Groups from Shader Reflection.md`
//! and `95-Uniform Buffer Pins and Backend Layout.md`.

use compiler_backend::ir::{self, UboFieldDesc, UboLayoutDesc};
use runtime::operations::prelude::DataType;
use runtime::operations::wgpu;
use std::collections::BTreeMap;
use utils::Result;

/// Reflects the bind-group interface across the given shader `stages`: vertex + fragment
/// for a render pipeline, a single compute stage, or any combination. One
/// `ir::BindGroupLayout` per bind group, sized to the highest group index any
/// global binds to (a group with no declared globals yields an empty desc, so
/// the dense pipeline-layout array wgpu requires stays index-aligned). An
/// entry's visibility is the union of the stages that declare it (declaration
/// is a superset of use, so this is always wgpu-valid).
/// Unused-but-declared globals are included: naga does not dead-code-strip them
/// (see the `unused_globals_are_reflected` test, which guards this against a
/// future naga bump).
pub fn reflect_bind_group_layouts(
    stages: &[(&naga::Module, wgpu::ShaderStages)],
) -> Result<Vec<ir::BindGroupLayout>> {
    // Union per (group, binding): stages that share an interface (e.g. a custom
    // vertex re-declaring the fragment's) must agree, and the entry's visibility
    // is the union of the stages that declare it.
    let mut bindings = BTreeMap::<(u32, u32), ir::BindGroupLayoutEntry>::new();
    for &(module, stage) in stages {
        for (_, global) in module.global_variables.iter() {
            let Some(resource_binding) = &global.binding else {
                continue; // Not a bound resource (entry-point IO, private global, ...).
            };
            let entry = reflect_global(module, global, resource_binding, stage)?;
            let key = (resource_binding.group, resource_binding.binding);
            match bindings.get_mut(&key) {
                None => {
                    bindings.insert(key, entry);
                }
                Some(existing)
                    if existing.name == entry.name && existing.entry.ty == entry.entry.ty =>
                {
                    existing.entry.visibility |= entry.entry.visibility;
                }
                Some(existing) => {
                    return Err(format!(
                        "shader stages disagree on binding (group {}, binding {}): {existing:?} vs {entry:?}",
                        key.0, key.1
                    )
                    .into());
                }
            }
        }
    }

    let group_count = bindings
        .keys()
        .map(|(group, _)| group + 1)
        .max()
        .unwrap_or(0) as usize;
    let mut layouts = vec![ir::BindGroupLayout::default(); group_count];
    // BTreeMap iterates in ascending (group, binding) order, so each group's
    // entries come out sorted by binding.
    for ((group, _), entry) in bindings {
        layouts[group as usize].entries.push(entry);
    }
    Ok(layouts)
}

pub fn reflect_ubo_layout(module: &naga::Module, block_name: &str) -> Result<UboLayoutDesc> {
    for (_, ty) in module.types.iter() {
        if ty.name.as_deref() == Some(block_name)
            && let naga::ir::TypeInner::Struct { members, span } = &ty.inner
        {
            return ubo_layout_from_struct(module, members, *span, block_name);
        }
    }
    Err(format!("uniform block '{block_name}' not found in the shader").into())
}

/// Like `reflect_ubo_layout`, but looks the block up by its *binding* name - the
/// name `reflect_bind_group_layouts` reports (the global's own name, or its
/// type's for an instance-less GLSL block). Needed for WGSL, where
/// `var<uniform> params: Params` binds as `params` while the struct type is
/// `Params`, so a type-name lookup would miss it.
pub fn reflect_ubo_layout_of_binding(
    module: &naga::Module,
    binding_name: &str,
) -> Result<UboLayoutDesc> {
    for (_, global) in module.global_variables.iter() {
        if global.binding.is_none() {
            continue;
        }
        let ty = &module.types[global.ty];
        // The same naming rule as `reflect_global`.
        if global.name.as_deref().or(ty.name.as_deref()) != Some(binding_name) {
            continue;
        }
        let naga::ir::TypeInner::Struct { members, span } = &ty.inner else {
            return Err(
                format!("uniform binding '{binding_name}' is not a struct block").into(),
            );
        };
        return ubo_layout_from_struct(module, members, *span, binding_name);
    }
    Err(format!("uniform binding '{binding_name}' not found in the shader").into())
}

fn ubo_layout_from_struct(
    module: &naga::Module,
    members: &[naga::ir::StructMember],
    span: u32,
    block_name: &str,
) -> Result<UboLayoutDesc> {
    let fields = members
        .iter()
        .map(|member| {
            Ok(UboFieldDesc {
                name: member
                    .name
                    .clone()
                    .ok_or_else(|| format!("unnamed field in uniform block '{block_name}'"))?,
                offset: member.offset,
                data_type: reflect_field_data_type(module, member.ty, block_name)?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(UboLayoutDesc { size: span, fields })
}

/// Maps a UBO field's naga type to its GLSL-representation `DataType`. Only the
/// std140 scalar/vector/matrix types that have a `Value` counterpart are
/// supported; a type with no representation `Value` yet (e.g. `bvec`, non-square
/// matrix) errors here rather than silently mis-serializing. Adding one is a
/// `Value` variant + an arm here.
fn reflect_field_data_type(
    module: &naga::Module,
    ty: naga::Handle<naga::ir::Type>,
    block_name: &str,
) -> Result<DataType> {
    use naga::ir::{ScalarKind, TypeInner, VectorSize};
    let inner = &module.types[ty].inner;
    let unsupported = || -> utils::Error {
        format!("uniform block '{block_name}' has a field of unsupported type {inner:?}").into()
    };
    Ok(match inner {
        TypeInner::Scalar(scalar) => match scalar.kind {
            ScalarKind::Float => DataType::Float,
            ScalarKind::Sint => DataType::Int,
            ScalarKind::Uint => DataType::Uint,
            _ => return Err(unsupported()),
        },
        TypeInner::Vector { size, scalar } => match (scalar.kind, size) {
            (ScalarKind::Float, VectorSize::Bi) => DataType::Vec2,
            (ScalarKind::Float, VectorSize::Tri) => DataType::Vec3,
            (ScalarKind::Float, VectorSize::Quad) => DataType::Vec4,
            (ScalarKind::Sint, VectorSize::Bi) => DataType::IVec2,
            (ScalarKind::Sint, VectorSize::Tri) => DataType::IVec3,
            (ScalarKind::Sint, VectorSize::Quad) => DataType::IVec4,
            (ScalarKind::Uint, VectorSize::Bi) => DataType::UVec2,
            (ScalarKind::Uint, VectorSize::Tri) => DataType::UVec3,
            (ScalarKind::Uint, VectorSize::Quad) => DataType::UVec4,
            _ => return Err(unsupported()),
        },
        TypeInner::Matrix {
            columns,
            rows,
            scalar,
        } if scalar.kind == ScalarKind::Float => match (columns, rows) {
            (VectorSize::Tri, VectorSize::Tri) => DataType::Mat3,
            (VectorSize::Quad, VectorSize::Quad) => DataType::Mat4,
            _ => return Err(unsupported()),
        },
        _ => return Err(unsupported()),
    })
}

fn reflect_global(
    module: &naga::Module,
    global: &naga::GlobalVariable,
    resource_binding: &naga::ResourceBinding,
    stage: wgpu::ShaderStages,
) -> Result<ir::BindGroupLayoutEntry> {
    let ty = &module.types[global.ty];
    // An instance-less GLSL uniform block has no variable name; its name is the
    // block's (the type's).
    let Some(name) = global.name.clone().or_else(|| ty.name.clone()) else {
        return Err(format!(
            "unnamed shader binding at (group {}, binding {})",
            resource_binding.group, resource_binding.binding
        )
        .into());
    };

    let binding_type = match (global.space, &ty.inner) {
        (naga::AddressSpace::Uniform, _) => wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        (
            naga::AddressSpace::Handle,
            naga::ir::TypeInner::Image {
                dim: naga::ir::ImageDimension::D2,
                arrayed: false,
                class: naga::ir::ImageClass::Sampled { multi: false, .. },
            },
        ) => wgpu::BindingType::Texture {
            multisampled: false,
            view_dimension: wgpu::TextureViewDimension::D2,
            // naga carries no filterability info; `filterable` / `Filtering`
            // (below) are deliberate hardcodes matching the runtime's sampler
            // creation.
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
        },
        (
            naga::AddressSpace::Handle,
            naga::ir::TypeInner::Image {
                dim: naga::ir::ImageDimension::D2,
                arrayed: false,
                class: naga::ir::ImageClass::Depth { multi: false },
            },
        ) => wgpu::BindingType::Texture {
            multisampled: false,
            view_dimension: wgpu::TextureViewDimension::D2,
            sample_type: wgpu::TextureSampleType::Depth,
        },
        (naga::AddressSpace::Handle, naga::ir::TypeInner::Sampler { comparison: false }) => {
            wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)
        }
        (space, inner) => {
            return Err(format!(
                "unsupported shader binding '{name}' (address space {space:?}, type {inner:?})"
            )
            .into());
        }
    };

    Ok(ir::BindGroupLayoutEntry {
        name,
        entry: wgpu::BindGroupLayoutEntry {
            binding: resource_binding.binding,
            visibility: stage,
            ty: binding_type,
            count: None,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glsl::glsl_to_naga_module;

    fn parse(stage: naga::ShaderStage, code: &str) -> naga::Module {
        glsl_to_naga_module(code, stage, naga::FastHashMap::default())
            .expect("test fixture should compile")
    }

    fn names_and_bindings(layout: &ir::BindGroupLayout) -> Vec<(&str, u32)> {
        layout
            .entries
            .iter()
            .map(|entry| (entry.name.as_str(), entry.entry.binding))
            .collect()
    }

    const FULL_INTERFACE: &str = r"#version 450
layout(set = 0, binding = 0) uniform Params { float intensity; };
layout(set = 0, binding = 1) uniform texture2D fooCoollabTexture;
layout(set = 0, binding = 2) uniform sampler fooCoollabSampler;
layout(set = 0, binding = 3) uniform Sizes { vec2 fooCoollabSize; };
layout(set = 1, binding = 0) uniform RenderSize { vec2 RENDERSIZE; };
layout(location = 0) out vec4 color;
void main() {
    color = texture(sampler2D(fooCoollabTexture, fooCoollabSampler), fooCoollabSize / RENDERSIZE) * intensity;
}
";

    #[test]
    fn reflects_the_full_interface() {
        let module = parse(naga::ShaderStage::Fragment, FULL_INTERFACE);
        let layouts =
            reflect_bind_group_layouts(&[(&module, wgpu::ShaderStages::FRAGMENT)]).unwrap();

        assert_eq!(layouts.len(), 2);
        assert_eq!(
            names_and_bindings(&layouts[0]),
            vec![
                ("Params", 0),
                ("fooCoollabTexture", 1),
                ("fooCoollabSampler", 2),
                ("Sizes", 3),
            ]
        );
        assert_eq!(names_and_bindings(&layouts[1]), vec![("RenderSize", 0)]);
        assert!(matches!(
            layouts[0].entries[0].entry.ty,
            wgpu::BindingType::Buffer { .. }
        ));
        assert!(matches!(
            layouts[0].entries[1].entry.ty,
            wgpu::BindingType::Texture { .. }
        ));
        assert!(matches!(
            layouts[0].entries[2].entry.ty,
            wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)
        ));
        assert!(matches!(
            layouts[1].entries[0].entry.ty,
            wgpu::BindingType::Buffer { .. }
        ));
    }

    /// ISF shaders declare inputs they never read; the bind groups still supply
    /// them, so reflection must see them. This is the property that made wgpu's
    /// auto-layout (which strips unused bindings) unusable - and the tripwire
    /// for a future naga bump that might start compacting unused globals.
    #[test]
    fn unused_globals_are_reflected() {
        let module = parse(
            naga::ShaderStage::Fragment,
            r"#version 450
layout(set = 0, binding = 0) uniform Params { float unusedField; };
layout(set = 0, binding = 1) uniform texture2D unusedCoollabTexture;
layout(set = 0, binding = 2) uniform sampler unusedCoollabSampler;
layout(location = 0) out vec4 color;
void main() { color = vec4(0.); }
",
        );
        let layouts =
            reflect_bind_group_layouts(&[(&module, wgpu::ShaderStages::FRAGMENT)]).unwrap();
        assert_eq!(layouts.len(), 1);
        assert_eq!(
            names_and_bindings(&layouts[0]),
            vec![
                ("Params", 0),
                ("unusedCoollabTexture", 1),
                ("unusedCoollabSampler", 2),
            ]
        );
    }

    /// A group with no declared globals still occupies its index (wgpu pipeline
    /// layouts are a dense array), so group 0 is padded empty here.
    #[test]
    fn empty_group_zero_is_padded() {
        let module = parse(
            naga::ShaderStage::Fragment,
            r"#version 450
layout(set = 1, binding = 0) uniform RenderSize { vec2 RENDERSIZE; };
layout(location = 0) out vec4 color;
void main() { color = vec4(RENDERSIZE, 0., 1.); }
",
        );
        let layouts =
            reflect_bind_group_layouts(&[(&module, wgpu::ShaderStages::FRAGMENT)]).unwrap();
        assert_eq!(layouts.len(), 2);
        assert!(layouts[0].entries.is_empty());
        assert_eq!(names_and_bindings(&layouts[1]), vec![("RenderSize", 0)]);
    }

    #[test]
    fn no_bindings_yields_no_groups() {
        let module = parse(
            naga::ShaderStage::Fragment,
            r"#version 450
layout(location = 0) out vec4 color;
void main() { color = vec4(0.); }
",
        );
        let layouts =
            reflect_bind_group_layouts(&[(&module, wgpu::ShaderStages::FRAGMENT)]).unwrap();
        assert!(layouts.is_empty());
    }

    #[test]
    fn stages_union_their_bindings() {
        let vertex = parse(
            naga::ShaderStage::Vertex,
            r"#version 450
layout(set = 0, binding = 0) uniform Params { float x; };
layout(set = 0, binding = 1) uniform texture2D vertexOnlyTexture;
void main() { gl_Position = vec4(x); }
",
        );
        let fragment = parse(
            naga::ShaderStage::Fragment,
            r"#version 450
layout(set = 0, binding = 0) uniform Params { float x; };
layout(location = 0) out vec4 color;
void main() { color = vec4(x); }
",
        );
        let layouts = reflect_bind_group_layouts(&[
            (&vertex, wgpu::ShaderStages::VERTEX),
            (&fragment, wgpu::ShaderStages::FRAGMENT),
        ])
        .unwrap();
        assert_eq!(layouts.len(), 1);
        // The shared (0,0) declaration agrees across stages -> one entry; the
        // vertex-only texture is added by the union.
        assert_eq!(
            names_and_bindings(&layouts[0]),
            vec![("Params", 0), ("vertexOnlyTexture", 1)]
        );
        // Visibility is the union of the declaring stages.
        assert_eq!(
            layouts[0].entries[0].entry.visibility,
            wgpu::ShaderStages::VERTEX_FRAGMENT
        );
        assert_eq!(
            layouts[0].entries[1].entry.visibility,
            wgpu::ShaderStages::VERTEX
        );
    }

    #[test]
    fn fragment_only_declarations_get_fragment_visibility() {
        let module = parse(naga::ShaderStage::Fragment, FULL_INTERFACE);
        let layouts =
            reflect_bind_group_layouts(&[(&module, wgpu::ShaderStages::FRAGMENT)]).unwrap();
        for layout in &layouts {
            for entry in &layout.entries {
                assert_eq!(entry.entry.visibility, wgpu::ShaderStages::FRAGMENT);
            }
        }
    }

    #[test]
    fn ubo_layout_reads_offsets_and_span() {
        let module = parse(
            naga::ShaderStage::Fragment,
            r"#version 450
layout(set = 0, binding = 0) uniform Params { float scale; vec4 tint; };
layout(location = 0) out vec4 color;
void main() { color = tint * scale; }
",
        );
        let layout = reflect_ubo_layout(&module, "Params").unwrap();
        assert_eq!(
            layout
                .fields
                .iter()
                .map(|field| (field.name.as_str(), field.offset, field.data_type))
                .collect::<Vec<_>>(),
            vec![("scale", 0, DataType::Float), ("tint", 16, DataType::Vec4),]
        );
        assert_eq!(layout.size, 32);
    }

    /// naga's struct span is the end of the last member, not rounded up to 16 -
    /// pins the gotcha the buffer size relies on.
    #[test]
    fn ubo_span_is_not_rounded_up() {
        let module = parse(
            naga::ShaderStage::Fragment,
            r"#version 450
layout(set = 0, binding = 0) uniform Params { float a; float b; };
layout(location = 0) out vec4 color;
void main() { color = vec4(a + b); }
",
        );
        let layout = reflect_ubo_layout(&module, "Params").unwrap();
        assert_eq!(layout.size, 8);
    }

    #[test]
    fn ubo_field_types_reflect_to_representation_data_types() {
        let module = parse(
            naga::ShaderStage::Fragment,
            r"#version 450
layout(set = 0, binding = 0) uniform Params {
    float a;
    int b;
    uint c;
    vec2 d;
    vec3 e;
    vec4 f;
    ivec2 g;
    uvec4 h;
};
layout(location = 0) out vec4 color;
void main() { color = vec4(a + float(b) + float(c) + d.x + e.y + f.z + float(g.x) + float(h.w)); }
",
        );
        let layout = reflect_ubo_layout(&module, "Params").unwrap();
        assert_eq!(
            layout
                .fields
                .iter()
                .map(|field| (field.name.as_str(), field.data_type))
                .collect::<Vec<_>>(),
            vec![
                ("a", DataType::Float),
                ("b", DataType::Int),
                ("c", DataType::Uint),
                ("d", DataType::Vec2),
                ("e", DataType::Vec3),
                ("f", DataType::Vec4),
                ("g", DataType::IVec2),
                ("h", DataType::UVec4),
            ]
        );
    }

    #[test]
    fn missing_ubo_block_errors() {
        let module = parse(
            naga::ShaderStage::Fragment,
            r"#version 450
layout(location = 0) out vec4 color;
void main() { color = vec4(0.); }
",
        );
        assert!(reflect_ubo_layout(&module, "Params").is_err());
    }

    #[test]
    fn conflicting_stage_declarations_error() {
        let fragment = parse(
            naga::ShaderStage::Fragment,
            r"#version 450
layout(set = 0, binding = 0) uniform Params { float x; };
layout(location = 0) out vec4 color;
void main() { color = vec4(x); }
",
        );
        let vertex = parse(
            naga::ShaderStage::Vertex,
            r"#version 450
layout(set = 0, binding = 0) uniform texture2D notAUbo;
void main() { gl_Position = vec4(0.); }
",
        );
        assert!(
            reflect_bind_group_layouts(&[
                (&vertex, wgpu::ShaderStages::VERTEX),
                (&fragment, wgpu::ShaderStages::FRAGMENT),
            ])
            .is_err()
        );
    }
}
