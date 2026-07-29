//! Computes the byte layout (per-field offset + total size) of a uniform buffer
//! from its field data types, using naga. We build the equivalent GLSL uniform
//! block and read back the offsets naga assigns, so the layout matches the real
//! shader's (which goes through the same naga uniform-block layout). This is a
//! contained, UBO-only use of naga - not full shader compilation. The
//! `DataType -> GLSL type` mapping here is the contract the frontend's UBO field
//! emission must agree with. See `6-Uniform Buffer as Operation.md` and
//! `95-Uniform Buffer Pins and Backend Layout.md`.

use naga::front::glsl;
use runtime::operations::prelude::DataType;
use utils::Result;

const UBO_NAME: &str = "_coollab_UniformBufferObject";

pub struct UboLayout {
    pub offsets: Vec<u32>,
    pub size: u32,
}

/// `field_types` are the uniform fields in declaration order.
pub fn ubo_layout(field_types: &[DataType]) -> Result<UboLayout> {
    if field_types.is_empty() {
        return Ok(UboLayout {
            offsets: Vec::new(),
            size: 0,
        });
    }
    let module = parse_ubo_module(field_types)?;
    read_layout(&module)
}

fn parse_ubo_module(field_types: &[DataType]) -> Result<naga::Module> {
    let glsl_code = build_glsl(field_types)?;
    glsl::Frontend::default()
        .parse(
            &glsl::Options {
                stage: naga::ShaderStage::Fragment,
                defines: naga::FastHashMap::default(),
            },
            &glsl_code,
        )
        .map_err(|e| {
            format!(
                "Failed to compute uniform-buffer layout: {}",
                e.emit_to_string(&glsl_code)
            )
            .into()
        })
}

fn build_glsl(field_types: &[DataType]) -> Result<String> {
    let mut fields = String::new();
    for (i, &data_type) in field_types.iter().enumerate() {
        fields.push_str(&format!("    {} field{i};\n", glsl_ubo_type(data_type)?));
    }
    Ok(format!(
        r"#version 450
layout(set = 0, binding = 0) uniform {UBO_NAME} {{
{fields}}} _coollab_ubo;
layout(location = 0) out vec4 _coollab_fragColor;
void main() {{ _coollab_fragColor = vec4(0.0); }}
"
    ))
}

fn read_layout(module: &naga::Module) -> Result<UboLayout> {
    for (_, ty) in module.types.iter() {
        if ty.name.as_deref() == Some(UBO_NAME)
            && let naga::ir::TypeInner::Struct { members, span } = &ty.inner
        {
            return Ok(UboLayout {
                offsets: members.iter().map(|member| member.offset).collect(),
                size: *span,
            });
        }
    }
    Err(format!("uniform-buffer struct '{UBO_NAME}' not found in the compiled module").into())
}

/// The GLSL type used to store a value of this data type in a uniform buffer.
/// `Bool`/`Event` are stored as `uint` (the shader converts on read), matching
/// the frontend's UBO field emission.
fn glsl_ubo_type(data_type: DataType) -> Result<&'static str> {
    match data_type {
        DataType::Float | DataType::Time => Ok("float"),
        DataType::Int | DataType::Enum | DataType::FrameIndex => Ok("int"),
        DataType::Bool | DataType::Event => Ok("uint"),
        DataType::Vec2 => Ok("vec2"),
        DataType::ImageSize => Ok("ivec2"),
        DataType::Vec4 | DataType::Color | DataType::Date => Ok("vec4"),
        DataType::Image
        | DataType::UniformBuffer
        | DataType::Buffer
        | DataType::MultiChannelBuffer
        | DataType::Shader
        | DataType::RenderPipeline
        | DataType::FontSystem
        | DataType::TextLayout
        | DataType::GlyphAtlas
        | DataType::String
        | DataType::RichText
        | DataType::Path => {
            Err(format!("data type {data_type:?} cannot be a uniform-buffer field").into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(field_types: &[DataType]) -> UboLayout {
        ubo_layout(field_types).expect("layout should compute")
    }

    #[test]
    fn empty_buffer() {
        let l = layout(&[]);
        assert!(l.offsets.is_empty());
        assert_eq!(l.size, 0);
    }

    #[test]
    fn scalars_pack_tightly() {
        // Two 4-byte scalars pack at 0 and 4; naga's struct span is the end of
        // the last member (8), not rounded up to a vec4 boundary.
        let l = layout(&[DataType::Float, DataType::Int]);
        assert_eq!(l.offsets, vec![0, 4]);
        assert_eq!(l.size, 8);
    }

    #[test]
    fn vec4_aligns_to_16() {
        // float at 0; vec4 must start at a 16-byte boundary.
        let l = layout(&[DataType::Float, DataType::Vec4]);
        assert_eq!(l.offsets, vec![0, 16]);
        assert_eq!(l.size, 32);
    }

    #[test]
    fn vec2_aligns_to_8() {
        let l = layout(&[DataType::Float, DataType::Vec2]);
        assert_eq!(l.offsets, vec![0, 8]);
        assert_eq!(l.size, 16);
    }

    #[test]
    fn bool_stored_as_uint_size_4() {
        // Bool is stored as a 4-byte uint, so it packs like a scalar.
        let l = layout(&[DataType::Bool, DataType::Float]);
        assert_eq!(l.offsets, vec![0, 4]);
        assert_eq!(l.size, 8);
    }

    #[test]
    fn non_gpu_type_errors() {
        assert!(ubo_layout(&[DataType::String]).is_err());
    }
}
