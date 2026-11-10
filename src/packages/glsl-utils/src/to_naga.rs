//! Thin wrapper around naga's GLSL frontend: parse + validate -> `naga::Module`,
//! and the inverse `naga::Module` -> WGSL string for handoff to the runtime.

use naga::front::glsl;
use naga::valid::{Capabilities, ValidationFlags, Validator};
#[cfg(not(target_arch = "wasm32"))]
use utils::{internal_error, panic_message};
use utils::{Result, ResultExt, user_error};

pub fn glsl_to_naga_module(
    glsl_code: &str,
    shader_stage: naga::ShaderStage,
    defines: naga::FastHashMap<String, String>,
) -> Result<naga::Module> {
    // naga's GLSL parser uses deep recursion that can overflow the default thread stack
    // on large shaders. We run it on a thread with a larger stack to avoid this.
    // 8 MB stack - enough for very large shaders (default is typically 1-2 MB)
    // A browser has no threads: there it runs inline, on the stack size set for
    // the wasm target in `src/.cargo/config.toml` (`189-Browser Build Check.md`).
    #[cfg(not(target_arch = "wasm32"))]
    {
        const STACK_SIZE: usize = 8 * 1024 * 1024;

        let glsl_code = glsl_code.to_owned();
        let handle = std::thread::Builder::new()
            .stack_size(STACK_SIZE)
            .spawn(move || parse_and_validate(&glsl_code, shader_stage, defines))
            .context("failed to spawn the GLSL compilation thread")?;

        handle.join().map_err(|panic| {
            internal_error!(
                "the GLSL compilation thread panicked: {}",
                panic_message(&*panic)
            )
        })?
    }
    #[cfg(target_arch = "wasm32")]
    {
        parse_and_validate(glsl_code, shader_stage, defines)
    }
}

fn parse_and_validate(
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

    let mut validator = Validator::new(ValidationFlags::all(), Capabilities::all()); // TODO(Compiler) maybe not all capabilities, but just the ones we set in our device?
    validator
        .validate(&module)
        .map_err(|error| shader_error(error.emit_to_string(glsl_code)))?;

    Ok(module)
}

pub fn naga_module_to_wgsl(module: &naga::Module) -> Result<String> {
    // We validate again because Writer::write() requires ModuleInfo.
    // TODO(Compiler) avoid double validation by returning ModuleInfo from glsl_to_naga_module()
    let info = Validator::new(ValidationFlags::all(), Capabilities::all())
        .validate(module)
        .internal_context("the generated module does not validate")?;

    let mut wgsl = String::new();
    naga::back::wgsl::Writer::new(&mut wgsl, naga::back::wgsl::WriterFlags::empty())
        .write(module, &info)
        .internal_context("the generated module cannot be written as WGSL")?;

    Ok(wgsl)
}
