use crate::error::*;
use naga::front::glsl;
use naga::valid::{Capabilities, ValidationFlags, Validator};

pub fn glsl_to_naga_module(
    glsl_code: &str,
    shader_stage: naga::ShaderStage,
    defines: naga::FastHashMap<String, String>,
) -> Result<naga::Module> {
    let module = glsl::Frontend::default() // TODO reuse the Frontend to improve performance
        .parse(
            &glsl::Options {
                stage: shader_stage,
                defines,
            },
            glsl_code,
        )
        .map_err(|e| {
            format!(
                "{error:#}\n\n{glsl_code:#}",
                error = e.emit_to_string(glsl_code)
            )
        })?;

    let mut validator = Validator::new(ValidationFlags::all(), Capabilities::all()); // TODO maybe not all capabilities, but just the ones we set in our device?
    validator.validate(&module).map_err(|e| {
        format!(
            "{error:#}\n\n{glsl_code:#}",
            error = e.emit_to_string(glsl_code)
        )
    })?;

    Ok(module)
}
