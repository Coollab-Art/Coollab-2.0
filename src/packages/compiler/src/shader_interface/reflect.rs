//! Reflects a shader module's declared interface; the shader is the source of
//! truth. See `110-Bind Groups from Shader Reflection.md` and
//! `95-Uniform Buffer Pins and Backend Layout.md`.

use super::bind_group_layout::{BindGroupLayout, BindGroupLayoutEntry};
use super::length_reads::globals_whose_length_is_read;
use super::mip_reads::{LevelReads, textures_read_above_level_zero};
use crate::ir::{StorageContent, TextureSampling, UboField, UboLayout};
use slots::{Encoding, FloatWidth, IntWidth};

use runtime::buffer_element_size_in_bytes;
use runtime::operations::wgpu;
use std::collections::{BTreeMap, BTreeSet};
use utils::{OptionExt, internal_error, unsupported_error, user_error};
use utils::{Result, list_by_similarity};

/// Reflects the bind-group interface across the given shader `stages`: vertex + fragment
/// for a render pipeline, a single compute stage, or any combination. One
/// `BindGroupLayout` per bind group, sized to the highest group index any
/// global binds to (a group with no declared globals yields an empty layout, so
/// the dense pipeline-layout array wgpu requires stays index-aligned). An
/// entry's visibility is the union of the stages that declare it (declaration
/// is a superset of use, so this is always wgpu-valid).
/// Unused-but-declared globals are included: naga does not dead-code-strip them
/// (see the `unused_globals_are_reflected` test, which guards this against a
/// future naga bump).
pub fn reflect_bind_group_layouts(
    stages: &[(&naga::Module, wgpu::ShaderStages)],
) -> Result<Vec<BindGroupLayout>> {
    // Union per (group, binding): stages that share an interface (e.g. a custom
    // vertex re-declaring the fragment's) must agree, and the entry's visibility
    // is the union of the stages that declare it.
    let mut bindings = BTreeMap::<(u32, u32), BindGroupLayoutEntry>::new();
    for &(module, stage) in stages {
        let read_above_level_zero = textures_read_above_level_zero(module);
        let length_read = globals_whose_length_is_read(module);
        for (handle, global) in module.global_variables.iter() {
            let Some(resource_binding) = &global.binding else {
                continue; // Not a bound resource (entry-point IO, private global, ...).
            };
            let mut entry = reflect_global(module, global, resource_binding, stage)?;
            if entry.sampling == TextureSampling::LevelZero
                && let Some(reads) = read_above_level_zero.get(&handle)
            {
                entry.sampling = sampling_of(module, reads);
            }
            entry.length_read = length_read.contains(&handle);
            let key = (resource_binding.group, resource_binding.binding);
            match bindings.get_mut(&key) {
                None => {
                    bindings.insert(key, entry);
                }
                Some(existing)
                    if existing.name == entry.name
                        && existing.entry.ty == entry.entry.ty
                        && existing.storage == entry.storage =>
                {
                    existing.entry.visibility |= entry.entry.visibility;
                    existing.sampling.merge(entry.sampling);
                    existing.length_read |= entry.length_read;
                }
                Some(existing) => {
                    return Err(user_error!(
                        "shader stages disagree on binding (group {}, binding {}): {existing:?} vs {entry:?}",
                        key.0,
                        key.1
                    )
                    .fix("declare the binding with the same name and type in every shader stage"));
                }
            }
        }
    }

    let group_count = bindings
        .keys()
        .map(|(group_index, _)| group_index + 1)
        .max()
        .unwrap_or(0) as usize;
    let mut layouts = vec![BindGroupLayout::default(); group_count];
    // BTreeMap iterates in ascending (group, binding) order, so each group's
    // entries come out sorted by binding.
    for ((group_index, _), entry) in bindings {
        layouts[group_index as usize].entries.push(entry);
    }
    Ok(layouts)
}

/// How a texture read as `reads` is sampled, its samplers by name. One the
/// shader leaves unnamed can't be bound by name, so its reads count whatever
/// the sampler: never too few levels.
fn sampling_of(module: &naga::Module, reads: &LevelReads) -> TextureSampling {
    let LevelReads::Through(samplers) = reads else {
        return TextureSampling::AboveLevelZero;
    };
    let names: Option<BTreeSet<String>> = samplers
        .iter()
        .map(|sampler| module.global_variables[*sampler].name.clone())
        .collect();
    match names {
        Some(names) => TextureSampling::AboveLevelZeroThrough(names),
        None => TextureSampling::AboveLevelZero,
    }
}

/// One `@location` input of a vertex stage, as the buffer that feeds it: the
/// name it is declared under, and how many floats each vertex contributes.
#[derive(Debug, Clone)]
pub struct VertexAttribute {
    pub name: String,
    pub shader_location: u32,
    pub components: usize,
    /// What its buffer holds for it: the float vector of its type, unless the
    /// pass declares more (`VertexAttributes::declare`).
    pub encoding: Encoding,
}

impl VertexAttribute {
    pub fn format(&self) -> Result<wgpu::VertexFormat> {
        Ok(match self.components {
            1 => wgpu::VertexFormat::Float32,
            2 => wgpu::VertexFormat::Float32x2,
            3 => wgpu::VertexFormat::Float32x3,
            4 => wgpu::VertexFormat::Float32x4,
            other => {
                return Err(internal_error!(
                    "the '{}' vertex attribute has {other} components, which no vertex format covers",
                    self.name
                ));
            }
        })
    }
}

/// Reflects the `@vertex` entry point's `@location` inputs, in location order -
/// one per vertex buffer the pipeline will want. Reads them off the entry
/// point's arguments, whether declared inline or grouped in a struct;
/// `@builtin` arguments (`vertex_index`, ...) are skipped, since the pipeline
/// feeds those itself. Only float scalars and vectors are supported, matching
/// the `Vec<f32>` a `DtnVertexBuffer` holds for now.
pub fn reflect_vertex_attributes(module: &naga::Module) -> Result<Vec<VertexAttribute>> {
    let entry_point = module
        .entry_points
        .iter()
        .find(|entry_point| entry_point.stage == naga::ShaderStage::Vertex)
        .context("the vertex shader declares no @vertex entry point")?;

    let mut attributes = Vec::new();
    for argument in &entry_point.function.arguments {
        match &argument.binding {
            Some(binding) => {
                push_vertex_attribute(
                    module,
                    argument.name.as_deref(),
                    argument.ty,
                    binding,
                    &mut attributes,
                )?;
            }
            // An unbound argument is the struct grouping the real inputs, each
            // member carrying its own binding.
            None => {
                let naga::ir::TypeInner::Struct { members, .. } = &module.types[argument.ty].inner
                else {
                    return Err(internal_error!(
                        "a vertex entry-point argument has neither a @location/@builtin binding nor a struct type"
                    ));
                };
                for member in members {
                    let Some(binding) = &member.binding else {
                        continue;
                    };
                    push_vertex_attribute(
                        module,
                        member.name.as_deref(),
                        member.ty,
                        binding,
                        &mut attributes,
                    )?;
                }
            }
        }
    }

    attributes.sort_by_key(|attribute| attribute.shader_location);
    Ok(attributes)
}

fn push_vertex_attribute(
    module: &naga::Module,
    name: Option<&str>,
    ty: naga::Handle<naga::ir::Type>,
    binding: &naga::ir::Binding,
    attributes: &mut Vec<VertexAttribute>,
) -> Result<()> {
    let naga::ir::Binding::Location { location, .. } = binding else {
        return Ok(()); // A @builtin the pipeline supplies itself.
    };
    let name =
        name.with_context(|| format!("the vertex input at @location({location}) is unnamed"))?;
    let components = float_component_count(module, ty, name)?;
    let encoding = match components {
        1 => Encoding::Number(FloatWidth::F32),
        2 => Encoding::Vector2(FloatWidth::F32),
        3 => Encoding::Vector3(FloatWidth::F32),
        4 => Encoding::Vector4(FloatWidth::F32),
        other => {
            return Err(internal_error!(
                "the '{name}' vertex input has {other} components, which no vertex format covers"
            ));
        }
    };
    attributes.push(VertexAttribute {
        name: name.to_owned(),
        shader_location: *location,
        components,
        encoding,
    });
    Ok(())
}

/// One `@location` output of a fragment stage - the color attachment the pass
/// must render into at that slot.
#[derive(Debug, Clone)]
pub struct FragmentOutput {
    /// `None` for an inline result (`-> @location(0) vec4f`), which the language
    /// gives no way to name. Such a result is necessarily the *only* output: an
    /// entry point returns one value, and the multi-output form (a struct) names
    /// every member. So an unnamed output is exactly the case where there is
    /// nothing to address by name and no ordering to get wrong.
    pub name: Option<String>,
    pub location: u32,
}

/// Reflects the `@fragment` entry point's `@location` outputs, in location
/// order. Reads them off the entry point's result, whether declared inline or as
/// a struct of named members; `@builtin` outputs (`frag_depth`, ...) are skipped.
/// A shader with no result at all (a depth-only pass) reflects to an empty set.
pub fn reflect_fragment_outputs(module: &naga::Module) -> Result<Vec<FragmentOutput>> {
    let entry_point = module
        .entry_points
        .iter()
        .find(|entry_point| entry_point.stage == naga::ShaderStage::Fragment)
        .context("the fragment shader declares no @fragment entry point")?;

    let mut outputs = Vec::new();
    if let Some(result) = &entry_point.function.result {
        match &result.binding {
            Some(binding) => push_fragment_output(None, binding, &mut outputs),
            // An unbound result is the struct grouping the real outputs, each
            // member carrying its own binding.
            None => {
                let naga::ir::TypeInner::Struct { members, .. } = &module.types[result.ty].inner
                else {
                    return Err(internal_error!(
                        "the fragment entry point's result has neither a @location/@builtin binding nor a struct type"
                    ));
                };
                for member in members {
                    let Some(binding) = &member.binding else {
                        continue;
                    };
                    push_fragment_output(member.name.as_deref(), binding, &mut outputs);
                }
            }
        }
    }

    outputs.sort_by_key(|output| output.location);
    Ok(outputs)
}

fn push_fragment_output(
    name: Option<&str>,
    binding: &naga::ir::Binding,
    outputs: &mut Vec<FragmentOutput>,
) {
    let naga::ir::Binding::Location { location, .. } = binding else {
        return; // A @builtin (frag_depth, sample_mask), not a color attachment.
    };
    outputs.push(FragmentOutput {
        name: name.map(str::to_owned),
        location: *location,
    });
}

fn float_component_count(
    module: &naga::Module,
    ty: naga::Handle<naga::ir::Type>,
    name: &str,
) -> Result<usize> {
    use naga::ir::{ScalarKind, TypeInner};
    match &module.types[ty].inner {
        TypeInner::Scalar(scalar) if scalar.kind == ScalarKind::Float => Ok(1),
        TypeInner::Vector { size, scalar } if scalar.kind == ScalarKind::Float => {
            Ok(*size as usize)
        }
        inner => Err(unsupported_error!(
            "the '{name}' vertex input has type {inner:?}; only float scalars and vectors are supported"
        )),
    }
}

/// The byte layout of the uniform block `block_name`, read off the shader rather
/// than assumed: naga's `span` is the end of the last member, not rounded up to
/// std140's 16 (a `{ float; int; }` block spans 8). The buffer is written from
/// this same layout, so it agrees with the shader either way.
pub fn reflect_ubo_layout(module: &naga::Module, block_name: &str) -> Result<UboLayout> {
    for (_, ty) in module.types.iter() {
        if ty.name.as_deref() == Some(block_name)
            && let naga::ir::TypeInner::Struct { members, span } = &ty.inner
        {
            return ubo_layout_from_struct(module, members, *span, block_name);
        }
    }
    let declared = module
        .types
        .iter()
        .filter(|(_, ty)| matches!(ty.inner, naga::ir::TypeInner::Struct { .. }))
        .filter_map(|(_, ty)| ty.name.as_deref());
    Err(internal_error!(
        "uniform block '{block_name}' not found in the shader. It declares the blocks: {}",
        list_by_similarity(block_name, declared)
    ))
}

/// Like `reflect_ubo_layout`, but looks the block up by its *binding* name - the
/// name `reflect_bind_group_layouts` reports (the global's own name, or its
/// type's for an instance-less GLSL block). Needed for WGSL, where
/// `var<uniform> params: Params` binds as `params` while the struct type is
/// `Params`, so a type-name lookup would miss it.
pub fn reflect_ubo_layout_of_binding(
    module: &naga::Module,
    binding_name: &str,
) -> Result<UboLayout> {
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
            return Err(internal_error!(
                "uniform binding '{binding_name}' is not a struct block"
            ));
        };
        return ubo_layout_from_struct(module, members, *span, binding_name);
    }
    let declared = module
        .global_variables
        .iter()
        .filter(|(_, global)| global.binding.is_some())
        .filter_map(|(_, global)| {
            global
                .name
                .as_deref()
                .or(module.types[global.ty].name.as_deref())
        });
    Err(internal_error!(
        "uniform binding '{binding_name}' not found in the shader. It declares the bindings: {}",
        list_by_similarity(binding_name, declared)
    ))
}

fn ubo_layout_from_struct(
    module: &naga::Module,
    members: &[naga::ir::StructMember],
    span: u32,
    block_name: &str,
) -> Result<UboLayout> {
    let fields = members
        .iter()
        .map(|member| {
            let encoding = reflect_field_encoding(module, member.ty, block_name)?;
            Ok(UboField {
                role: None,
                name: member
                    .name
                    .clone()
                    .with_context(|| format!("unnamed field in uniform block '{block_name}'"))?,
                offset: member.offset,
                value_kind: encoding.kind(),
                encoding,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(UboLayout { size: span, fields })
}

/// Maps a UBO field's naga type to the `Encoding` it was declared with. Only
/// the std140 scalar/vector/matrix types are supported; anything else (`bvec`,
/// a non-square matrix, f16/f64) errors here rather than silently
/// mis-serializing.
fn reflect_field_encoding(
    module: &naga::Module,
    ty: naga::Handle<naga::ir::Type>,
    block_name: &str,
) -> Result<Encoding> {
    let inner = &module.types[ty].inner;
    encoding_of_value_type(inner).ok_or_else(|| {
        unsupported_error!("uniform block '{block_name}' has a field of unsupported type {inner:?}")
    })
}

/// What a storage binding holds: an array of elements, each as a buffer
/// stores it (`buffer_element_size_in_bytes`) - a number or a 2- or
/// 4-component vector - or a count, a `u32` or an `atomic<u32>`.
fn reflect_storage_content(
    module: &naga::Module,
    ty: naga::Handle<naga::ir::Type>,
    binding_name: &str,
) -> Result<StorageContent> {
    let inner = &module.types[ty].inner;
    let u32_scalar = naga::ir::Scalar {
        kind: naga::ir::ScalarKind::Uint,
        width: 4,
    };
    match inner {
        naga::ir::TypeInner::Scalar(scalar) | naga::ir::TypeInner::Atomic(scalar)
            if *scalar == u32_scalar =>
        {
            return Ok(StorageContent::Count);
        }
        _ => {}
    }
    // TODO(Slots) an array of structs is an interleaved Table: the particles
    // plan's.
    let unsupported = || {
        unsupported_error!(
            "the storage buffer '{binding_name}' holds {inner:?}: we only bind arrays of numbers - atomic ones included - and of 2- or 4-component vectors, and counts (`u32`, `atomic<u32>`)"
        )
    };
    let naga::ir::TypeInner::Array { base, stride, .. } = inner else {
        return Err(unsupported());
    };
    // An atomic is stored as its scalar.
    let element = match &module.types[*base].inner {
        naga::ir::TypeInner::Atomic(scalar) => {
            encoding_of_value_type(&naga::ir::TypeInner::Scalar(*scalar))
        }
        element => encoding_of_value_type(element),
    }
    .ok_or_else(unsupported)?;
    // A 3-component vector or a matrix is padded in an array, which no buffer
    // stores.
    match buffer_element_size_in_bytes(&element) {
        Ok(size) if size == u64::from(*stride) => Ok(StorageContent::Elements(element)),
        _ => Err(unsupported()),
    }
}

/// The encoding a shader's scalar, vector or square matrix of 32-bit numbers
/// is stored in; `None` for any other type (`bvec`, a non-square matrix,
/// f16/f64).
pub(crate) fn encoding_of_value_type(inner: &naga::ir::TypeInner) -> Option<Encoding> {
    use naga::ir::{ScalarKind, TypeInner, VectorSize};
    Some(match inner {
        TypeInner::Scalar(scalar) => match scalar.kind {
            ScalarKind::Float => Encoding::Number(FloatWidth::F32),
            ScalarKind::Sint => Encoding::Integer(IntWidth::I32),
            ScalarKind::Uint => Encoding::Integer(IntWidth::U32),
            _ => return None,
        },
        TypeInner::Vector { size, scalar } => match (scalar.kind, size) {
            (ScalarKind::Float, VectorSize::Bi) => Encoding::Vector2(FloatWidth::F32),
            (ScalarKind::Float, VectorSize::Tri) => Encoding::Vector3(FloatWidth::F32),
            (ScalarKind::Float, VectorSize::Quad) => Encoding::Vector4(FloatWidth::F32),
            (ScalarKind::Sint, VectorSize::Bi) => Encoding::IntVector2(IntWidth::I32),
            (ScalarKind::Sint, VectorSize::Tri) => Encoding::IntVector3(IntWidth::I32),
            (ScalarKind::Sint, VectorSize::Quad) => Encoding::IntVector4(IntWidth::I32),
            (ScalarKind::Uint, VectorSize::Bi) => Encoding::IntVector2(IntWidth::U32),
            (ScalarKind::Uint, VectorSize::Tri) => Encoding::IntVector3(IntWidth::U32),
            (ScalarKind::Uint, VectorSize::Quad) => Encoding::IntVector4(IntWidth::U32),
            _ => return None,
        },
        TypeInner::Matrix {
            columns,
            rows,
            scalar,
        } if scalar.kind == ScalarKind::Float => match (columns, rows) {
            (VectorSize::Tri, VectorSize::Tri) => Encoding::Matrix3(FloatWidth::F32),
            (VectorSize::Quad, VectorSize::Quad) => Encoding::Matrix4(FloatWidth::F32),
            _ => return None,
        },
        _ => return None,
    })
}

/// The encoding a shader's type holds a value of `encoding` in, the meaning of its numbers aside
/// (a colour's space, an angle's unit): what [`encoding_of_value_type`] reflects of the type
/// declaring it. `None` for an encoding no 32-bit shader type holds.
pub fn shader_layout_of(encoding: &Encoding) -> Option<Encoding> {
    use FloatWidth::F32;
    let number = Encoding::Number(F32);
    Some(match *encoding {
        Encoding::Number(F32)
        | Encoding::Integer(IntWidth::I32 | IntWidth::U32)
        | Encoding::Vector2(F32)
        | Encoding::Vector3(F32)
        | Encoding::Vector4(F32)
        | Encoding::IntVector2(IntWidth::I32 | IntWidth::U32)
        | Encoding::IntVector3(IntWidth::I32 | IntWidth::U32)
        | Encoding::IntVector4(IntWidth::I32 | IntWidth::U32)
        | Encoding::Matrix3(F32)
        | Encoding::Matrix4(F32) => *encoding,
        Encoding::Normalized(slots::NormalizedWidth::F32)
        | Encoding::Frequency(F32)
        | Encoding::RelativeDepth(F32)
        | Encoding::Angle { width: F32, .. }
        | Encoding::Rotation2D { width: F32, .. }
        | Encoding::Length { width: F32, .. }
        | Encoding::Duration(slots::TimeEncoding::Seconds(F32))
        | Encoding::TimePoint(slots::TimeEncoding::Seconds(F32)) => number,
        Encoding::Color {
            storage: slots::ColorStorage::Float { width: F32, .. },
            alpha: slots::AlphaEncoding::Straight | slots::AlphaEncoding::Premultiplied,
            ..
        }
        | Encoding::Radiance {
            width: F32,
            alpha: slots::AlphaEncoding::Straight | slots::AlphaEncoding::Premultiplied,
            ..
        } => Encoding::Vector4(F32),
        Encoding::Direction2D(F32)
        | Encoding::Position2D { width: F32, .. }
        | Encoding::Displacement2D { width: F32, .. }
        | Encoding::Size2D { width: F32, .. } => Encoding::Vector2(F32),
        Encoding::Direction3D {
            storage: slots::DirectionStorage::Float(F32),
            ..
        }
        | Encoding::Position3D { width: F32, .. } => Encoding::Vector3(F32),
        _ => return None,
    })
}

/// What the shader may do with a storage texture: read it, write it, or both.
fn storage_access(access: naga::ir::StorageAccess) -> wgpu::StorageTextureAccess {
    let loads = access.contains(naga::ir::StorageAccess::LOAD);
    let stores = access.contains(naga::ir::StorageAccess::STORE);
    match (loads, stores) {
        (true, true) => wgpu::StorageTextureAccess::ReadWrite,
        (true, false) => wgpu::StorageTextureAccess::ReadOnly,
        // naga gives every storage texture at least one access, so `(false,
        // false)` cannot happen; write-only is its default.
        (false, _) => wgpu::StorageTextureAccess::WriteOnly,
    }
}

/// naga's `StorageFormat` and wgpu's `TextureFormat` are two unrelated enums
/// here (the workspace naga fork is a different version from the one wgpu
/// bundles - see `guidelines/glsl.md`), so the mapping is spelled out. The names
/// match one-for-one, both being the WebGPU spec's, hence the macro. Keep it
/// exhaustive, with no catch-all arm: a naga bump that adds a format then fails
/// to compile instead of erroring at reflection on a legitimate shader.
macro_rules! map_storage_formats {
    ($($variant:ident),* $(,)?) => {
        fn storage_format_to_wgpu(format: naga::ir::StorageFormat) -> wgpu::TextureFormat {
            match format {
                $(naga::ir::StorageFormat::$variant => wgpu::TextureFormat::$variant,)*
            }
        }
    };
}
map_storage_formats!(
    R8Unorm,
    R8Snorm,
    R8Uint,
    R8Sint,
    R16Uint,
    R16Sint,
    R16Float,
    Rg8Unorm,
    Rg8Snorm,
    Rg8Uint,
    Rg8Sint,
    R32Uint,
    R32Sint,
    R32Float,
    Rg16Uint,
    Rg16Sint,
    Rg16Float,
    Rgba8Unorm,
    Rgba8Snorm,
    Rgba8Uint,
    Rgba8Sint,
    Bgra8Unorm,
    Rgb10a2Uint,
    Rgb10a2Unorm,
    Rg11b10Ufloat,
    R64Uint,
    Rg32Uint,
    Rg32Sint,
    Rg32Float,
    Rgba16Uint,
    Rgba16Sint,
    Rgba16Float,
    Rgba32Uint,
    Rgba32Sint,
    Rgba32Float,
    R16Unorm,
    R16Snorm,
    Rg16Unorm,
    Rg16Snorm,
    Rgba16Unorm,
    Rgba16Snorm,
);

/// The `@workgroup_size` of the module's single `@compute` entry point - what a
/// dispatch's workgroup counts must be derived from.
pub fn reflect_compute_workgroup_size(module: &naga::Module) -> Result<[u32; 3]> {
    let compute_entry_points: Vec<_> = module
        .entry_points
        .iter()
        .filter(|entry_point| entry_point.stage == naga::ShaderStage::Compute)
        .collect();
    match compute_entry_points.as_slice() {
        [entry_point] => Ok(entry_point.workgroup_size),
        [] => Err(internal_error!(
            "the compute shader declares no @compute entry point"
        )),
        several => Err(internal_error!(
            "the compute shader declares {} @compute entry points, but a pass dispatches one: {}",
            several.len(),
            several
                .iter()
                .map(|entry_point| entry_point.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

fn reflect_global(
    module: &naga::Module,
    global: &naga::GlobalVariable,
    resource_binding: &naga::ResourceBinding,
    stage: wgpu::ShaderStages,
) -> Result<BindGroupLayoutEntry> {
    let ty = &module.types[global.ty];
    // An instance-less GLSL uniform block has no variable name; its name is the
    // block's (the type's).
    let Some(name) = global.name.clone().or_else(|| ty.name.clone()) else {
        return Err(internal_error!(
            "unnamed shader binding at (group {}, binding {})",
            resource_binding.group,
            resource_binding.binding
        ));
    };

    let storage = match global.space {
        naga::AddressSpace::Storage { .. } => {
            Some(reflect_storage_content(module, global.ty, &name)?)
        }
        _ => None,
    };
    let binding_type = match (global.space, &ty.inner) {
        (naga::AddressSpace::Uniform, _) => wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        (naga::AddressSpace::Storage { access }, _) => wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage {
                read_only: !access.contains(naga::ir::StorageAccess::STORE),
            },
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
        (
            naga::AddressSpace::Handle,
            naga::ir::TypeInner::Image {
                dim: naga::ir::ImageDimension::D2,
                arrayed: false,
                class: naga::ir::ImageClass::Storage { format, access },
            },
        ) => wgpu::BindingType::StorageTexture {
            access: storage_access(*access),
            format: storage_format_to_wgpu(*format),
            view_dimension: wgpu::TextureViewDimension::D2,
        },
        (space, inner) => {
            return Err(unsupported_error!(
                "the shader binding '{name}' has an address space or type we do not support (address space {space:?}, type {inner:?})"
            ));
        }
    };

    // A depth texture has no levels to make (they are made by rendering
    // `vec4f`); a storage texture is never sampled.
    let sampling = match binding_type {
        wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { .. },
            ..
        } => TextureSampling::LevelZero,
        _ => TextureSampling::Ignored,
    };
    Ok(BindGroupLayoutEntry {
        name,
        entry: wgpu::BindGroupLayoutEntry {
            binding: resource_binding.binding,
            visibility: stage,
            ty: binding_type,
            count: None,
        },
        sampling,
        storage,
        // Read off the whole module, by `reflect_bind_group_layouts`.
        length_read: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use shader_utils::glsl_to_naga_module;

    fn parse(stage: naga::ShaderStage, code: &str) -> naga::Module {
        glsl_to_naga_module(code, stage, naga::FastHashMap::default())
            .expect("test fixture should compile")
    }

    fn names_and_bindings(layout: &BindGroupLayout) -> Vec<(&str, u32)> {
        layout
            .entries
            .iter()
            .map(|entry| (entry.name.as_str(), entry.entry.binding))
            .collect()
    }

    fn parse_wgsl(code: &str) -> naga::Module {
        naga::front::wgsl::parse_str(code).expect("test fixture should compile")
    }

    fn names_locations_and_components(attributes: &[VertexAttribute]) -> Vec<(&str, u32, usize)> {
        attributes
            .iter()
            .map(|attribute| {
                (
                    attribute.name.as_str(),
                    attribute.shader_location,
                    attribute.components,
                )
            })
            .collect()
    }

    /// The common shape: inputs grouped in a struct, declared out of location
    /// order, alongside a `@builtin` the pipeline supplies itself.
    #[test]
    fn vertex_attributes_come_out_in_location_order_without_builtins() {
        let module = parse_wgsl(
            r"
struct VertexInput {
    @location(2) uv: vec2f,
    @builtin(vertex_index) index: u32,
    @location(0) position: vec3f,
    @location(1) weight: f32,
};

@vertex
fn main(model: VertexInput) -> @builtin(position) vec4f {
    return vec4f(model.position, model.weight + model.uv.x + f32(model.index));
}
",
        );
        assert_eq!(
            names_locations_and_components(&reflect_vertex_attributes(&module).unwrap()),
            vec![("position", 0, 3), ("weight", 1, 1), ("uv", 2, 2)]
        );
    }

    /// Inputs declared directly on the entry point, rather than grouped.
    #[test]
    fn inline_vertex_arguments_are_reflected() {
        let module = parse_wgsl(
            r"
@vertex
fn main(@location(0) position: vec3f, @location(1) color: vec4f) -> @builtin(position) vec4f {
    return position.xyzz * color;
}
",
        );
        assert_eq!(
            names_locations_and_components(&reflect_vertex_attributes(&module).unwrap()),
            vec![("position", 0, 3), ("color", 1, 4)]
        );
    }

    /// A bufferless vertex stage reads only builtins, so it wants no buffers.
    #[test]
    fn a_bufferless_vertex_stage_has_no_attributes() {
        let module = parse_wgsl(
            r"
@vertex
fn main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    return vec4f(f32(index));
}
",
        );
        assert!(reflect_vertex_attributes(&module).unwrap().is_empty());
    }

    /// An integer attribute would need a non-float vertex format and a buffer
    /// that isn't `Vec<f32>`, so it errors here rather than mis-feeding the draw.
    #[test]
    fn a_non_float_vertex_input_errors() {
        let module = parse_wgsl(
            r"
@vertex
fn main(@location(0) bone: u32) -> @builtin(position) vec4f {
    return vec4f(f32(bone));
}
",
        );
        assert!(reflect_vertex_attributes(&module).is_err());
    }

    #[test]
    fn a_module_with_no_vertex_stage_errors() {
        let module = parse_wgsl(
            r"
@fragment
fn main() -> @location(0) vec4f { return vec4f(0.0); }
",
        );
        assert!(reflect_vertex_attributes(&module).is_err());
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

    /// ISF shaders declare inputs they never read; their passes still bind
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
                .map(|field| (field.name.as_str(), field.offset, field.encoding))
                .collect::<Vec<_>>(),
            vec![
                ("scale", 0, Encoding::Number(FloatWidth::F32)),
                ("tint", 16, Encoding::Vector4(FloatWidth::F32)),
            ]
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
                .map(|field| (field.name.as_str(), field.encoding))
                .collect::<Vec<_>>(),
            vec![
                ("a", Encoding::Number(FloatWidth::F32)),
                ("b", Encoding::Integer(IntWidth::I32)),
                ("c", Encoding::Integer(IntWidth::U32)),
                ("d", Encoding::Vector2(FloatWidth::F32)),
                ("e", Encoding::Vector3(FloatWidth::F32)),
                ("f", Encoding::Vector4(FloatWidth::F32)),
                ("g", Encoding::IntVector2(IntWidth::I32)),
                ("h", Encoding::IntVector4(IntWidth::U32)),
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

    const COMPUTE_WITH_STORAGE: &str = r"
@group(0) @binding(0) var t_source: texture_2d<f32>;
@group(0) @binding(1) var s_source: sampler;
@group(1) @binding(0) var output_tex: texture_storage_2d<rgba8unorm, write>;

@compute @workgroup_size(8, 4, 2)
fn main(@builtin(global_invocation_id) id: vec3u) {
    textureStore(output_tex, vec2i(id.xy), textureSampleLevel(t_source, s_source, vec2f(0.), 0.));
}
";

    /// A `texture_storage_2d` reflects to a `StorageTexture` binding carrying the
    /// format the shader declared - the format the pass writes it in.
    #[test]
    fn a_storage_texture_reflects_its_declared_format() {
        let module = parse_wgsl(COMPUTE_WITH_STORAGE);
        let layouts =
            reflect_bind_group_layouts(&[(&module, wgpu::ShaderStages::COMPUTE)]).unwrap();
        assert_eq!(
            layouts[1].entries[0].entry.ty,
            wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                format: wgpu::TextureFormat::Rgba8Unorm,
                view_dimension: wgpu::TextureViewDimension::D2,
            }
        );
    }

    /// Every storage access reflects: the pass takes what it binds on a pin,
    /// so a binding read back holds what its producer wrote.
    #[test]
    fn storage_bindings_reflect_their_access() {
        let module = parse_wgsl(
            r"
@group(0) @binding(0) var source: texture_storage_2d<r32float, read>;
@group(0) @binding(1) var accumulated: texture_storage_2d<r32float, read_write>;
@group(0) @binding(2) var<storage, read> values: array<f32>;
@group(0) @binding(3) var<storage, read_write> sums: array<f32>;
@compute @workgroup_size(1)
fn main() {
    textureStore(accumulated, vec2i(0), textureLoad(source, vec2i(0)));
    sums[0] = values[0];
}
",
        );
        let layouts =
            reflect_bind_group_layouts(&[(&module, wgpu::ShaderStages::COMPUTE)]).unwrap();
        let storage_texture_access = |binding: usize| match layouts[0].entries[binding].entry.ty {
            wgpu::BindingType::StorageTexture { access, .. } => access,
            other => panic!("not a storage texture: {other:?}"),
        };
        assert_eq!(
            storage_texture_access(0),
            wgpu::StorageTextureAccess::ReadOnly
        );
        assert_eq!(
            storage_texture_access(1),
            wgpu::StorageTextureAccess::ReadWrite
        );
        let storage_buffer_is_read_only =
            |binding: usize| match layouts[0].entries[binding].entry.ty {
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only },
                    ..
                } => read_only,
                other => panic!("not a storage buffer: {other:?}"),
            };
        assert!(storage_buffer_is_read_only(2));
        assert!(!storage_buffer_is_read_only(3));
    }

    /// A storage buffer is an array of the elements a column stores; an
    /// element padded in the array (a `vec3f`) or a struct is refused rather
    /// than bound with the wrong stride.
    #[test]
    fn a_storage_buffer_reflects_what_its_array_holds() {
        let element_of = |declaration: &str| {
            let module = naga::front::wgsl::parse_str(&format!(
                "@group(0) @binding(0) var<storage, read> values: {declaration};\n@compute @workgroup_size(1) fn main() {{}}"
            ))
            .unwrap();
            reflect_bind_group_layouts(&[(&module, wgpu::ShaderStages::COMPUTE)])
                .map(|layouts| layouts[0].entries[0].storage)
        };
        let elements = |encoding| Some(StorageContent::Elements(encoding));
        assert_eq!(
            element_of("array<f32>").unwrap(),
            elements(Encoding::Number(FloatWidth::F32))
        );
        assert_eq!(
            element_of("array<vec2f>").unwrap(),
            elements(Encoding::Vector2(FloatWidth::F32))
        );
        assert_eq!(
            element_of("array<vec4u>").unwrap(),
            elements(Encoding::IntVector4(IntWidth::U32))
        );
        assert_eq!(
            element_of("array<atomic<u32>>").unwrap(),
            elements(Encoding::Integer(IntWidth::U32))
        );
        assert!(element_of("array<vec3f>").is_err());
        assert!(element_of("array<mat4x4f>").is_err());
        assert!(element_of("i32").is_err());
    }

    /// A `u32`, or an `atomic<u32>` a shader appends through, is a count.
    #[test]
    fn a_storage_u32_reflects_as_a_count() {
        let module = naga::front::wgsl::parse_str(
            "@group(0) @binding(0) var<storage, read> count: u32;
@group(0) @binding(1) var<storage, read_write> appended: atomic<u32>;
@compute @workgroup_size(1) fn main() { atomicAdd(&appended, count); }",
        )
        .unwrap();
        let layouts =
            reflect_bind_group_layouts(&[(&module, wgpu::ShaderStages::COMPUTE)]).unwrap();
        for entry in &layouts[0].entries {
            assert_eq!(entry.storage, Some(StorageContent::Count));
        }
    }

    #[test]
    fn workgroup_size_comes_from_the_compute_entry_point() {
        let module = parse_wgsl(COMPUTE_WITH_STORAGE);
        assert_eq!(reflect_compute_workgroup_size(&module).unwrap(), [8, 4, 2]);
    }

    /// A pass dispatches one entry point, so it can't pick between several - nor
    /// work with none.
    #[test]
    fn a_shader_without_exactly_one_compute_entry_point_errs() {
        assert!(
            reflect_compute_workgroup_size(&parse_wgsl(
                r"
@fragment
fn main() -> @location(0) vec4f { return vec4f(1.); }
"
            ))
            .is_err()
        );
        assert!(
            reflect_compute_workgroup_size(&parse_wgsl(
                r"
@compute @workgroup_size(1) fn one() {}
@compute @workgroup_size(2) fn two() {}
"
            ))
            .is_err()
        );
    }
}
