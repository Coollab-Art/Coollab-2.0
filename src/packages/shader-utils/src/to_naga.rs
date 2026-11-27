//! Thin wrapper around naga's GLSL frontend: parse + validate -> `naga::Module`,
//! and the inverse `naga::Module` -> WGSL string for handoff to the runtime;
//! and the validator they and a user's WGSL go through.

use naga::front::glsl;
use naga::valid::{Capabilities, ValidationFlags, Validator};
use utils::{Result, ResultExt, user_error};

/// The stack naga's GLSL frontend needs: it recurses deeply, and a large
/// shader overflows a thread's default (1 MB for Windows' main thread, 2 MB
/// for another). What the apps give their task workers, and what the wasm
/// target's main thread gets (`src/.cargo/config.toml`). See
/// `230-Scene Compiles as Tasks.md`.
pub const NAGA_STACK_SIZE: usize = 8 * 1024 * 1024;

/// Must run on a thread with [`NAGA_STACK_SIZE`] of stack: a task worker
/// configured with it, or a browser's main thread.
pub fn glsl_to_naga_module(
    glsl_code: &str,
    shader_stage: naga::ShaderStage,
    defines: naga::FastHashMap<String, String>,
) -> Result<naga::Module> {
    // naga's report, with the code it points into.
    let shader_error = |report: String| user_error!("{report}\n\n{glsl_code}");

    let module = glsl::Frontend::default() // TODO(Compiler) reuse the Frontend to improve performance
        .parse(
            &glsl::Options {
                stage: shader_stage,
                defines,
            },
            glsl_code,
        )
        .map_err(|error| shader_error(error.emit_to_string(glsl_code)))?;

    validator()
        .validate(&module)
        .map_err(|error| shader_error(error.emit_to_string(glsl_code)))?;

    Ok(module)
}

pub fn naga_module_to_wgsl(module: &naga::Module) -> Result<String> {
    // We validate again because Writer::write() requires ModuleInfo.
    // TODO(Compiler) avoid double validation by returning ModuleInfo from glsl_to_naga_module()
    let info = validator()
        .validate(module)
        .internal_context("the generated module does not validate")?;

    let mut wgsl = String::new();
    naga::back::wgsl::Writer::new(&mut wgsl, naga::back::wgsl::WriterFlags::empty())
        .write(module, &info)
        .internal_context("the generated module cannot be written as WGSL")?;

    Ok(wgsl)
}

/// The validator for shader code a user wrote, GLSL or WGSL. Without
/// `POINTER_ARGUMENT_INTO_PART_OF_VARIABLE`: wgpu's SPIR-V backend panics on
/// such an argument (`&array[0]` passed to a function), so it is refused where
/// the user's code enters, with its spans; the runtime's `create_shader_module`
/// refuses it again in every module (`304-Naga Pointer Arguments.md`).
pub fn validator() -> Validator {
    Validator::new(
        ValidationFlags::all(),
        // Every capability but that one, whatever the device: wgpu checks each module against
        // the device's features at the runtime boundary, as an error, and the compiler knows no
        // device.
        Capabilities::all() - Capabilities::POINTER_ARGUMENT_INTO_PART_OF_VARIABLE,
    )
}
