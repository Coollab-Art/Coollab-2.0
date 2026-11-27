//! The one way a shader module is created: wgpu's own naga panics in its SPIR-V backend on some
//! WGSL its validator accepts, ending the app on Vulkan, so each module is parsed here with that
//! naga and refused first (`304-Naga Pointer Arguments.md`).

use utils::Result;
#[cfg(not(target_arch = "wasm32"))]
use utils::{ResultExt, user_error};

/// `wgsl` as a shader module, or an error where wgpu's naga would panic on it. Every module
/// reaching here is ours, or holds a user's code the compiler already validated, so a refusal is a
/// bug.
pub fn create_shader_module(
    device: &wgpu::Device,
    label: &str,
    wgsl: &str,
) -> Result<wgpu::ShaderModule> {
    // A browser's WebGPU compiles WGSL itself, refusing such a pointer as an error.
    #[cfg(not(target_arch = "wasm32"))]
    verify_wgpu_naga_can_compile(wgsl).with_internal_context(|| format!("compiling {label}"))?;

    #[expect(
        clippy::disallowed_methods,
        reason = "the one place a shader module is created"
    )]
    // The text, not the module the check parsed: wgpu keeps it for its errors' source spans and,
    // in debug builds, for a graphics debugger's source-level view, and parses it against the
    // device's features.
    Ok(device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(wgsl.into()),
    }))
}

/// Errs on WGSL wgpu's naga would panic on, or fails to parse. Public for the compiler's test
/// keeping its own validator refusing the same (`shader_utils::validator`).
#[cfg(not(target_arch = "wasm32"))]
pub fn verify_wgpu_naga_can_compile(wgsl: &str) -> Result<()> {
    let module = wgpu::naga::front::wgsl::parse_str(wgsl).map_err(|error| {
        user_error!(
            "the shader does not compile:\n{}",
            error.emit_to_string(wgsl)
        )
    })?;
    match function_passing_pointer_into_part_of_variable(&module) {
        Some(function) => Err(user_error!(
            "`{function}` passes a pointer into part of a variable to a function, which crashes the Vulkan backend"
        )),
        None => Ok(()),
    }
}

/// The name of a function of `module` passing a function a pointer into part of a variable (an
/// array element, a struct member, a vector component) rather than to a whole variable, if any.
#[cfg(not(target_arch = "wasm32"))]
fn function_passing_pointer_into_part_of_variable(module: &wgpu::naga::Module) -> Option<&str> {
    let functions = module.functions.iter().map(|(_, function)| {
        let name = function.name.as_deref().unwrap_or("an unnamed function");
        (name, function)
    });
    let entry_points = (module.entry_points.iter())
        .map(|entry_point| (entry_point.name.as_str(), &entry_point.function));
    functions
        .chain(entry_points)
        .find(|(_, function)| {
            block_passes_pointer_into_part_of_variable(module, function, &function.body)
        })
        .map(|(name, _)| name)
}

#[cfg(not(target_arch = "wasm32"))]
fn block_passes_pointer_into_part_of_variable(
    module: &wgpu::naga::Module,
    function: &wgpu::naga::Function,
    block: &wgpu::naga::Block,
) -> bool {
    use wgpu::naga::{Expression, Statement, TypeInner};
    let in_block = |block| block_passes_pointer_into_part_of_variable(module, function, block);
    block.iter().any(|statement| match statement {
        Statement::Call {
            function: callee,
            arguments,
            ..
        } => (module.functions[*callee].arguments.iter().zip(arguments)).any(
            |(parameter, &argument)| {
                let is_pointer = matches!(
                    module.types[parameter.ty].inner,
                    TypeInner::Pointer { .. } | TypeInner::ValuePointer { .. }
                );
                let points_to_whole_variable = matches!(
                    function.expressions[argument],
                    Expression::LocalVariable(_)
                        | Expression::GlobalVariable(_)
                        | Expression::FunctionArgument(_)
                );
                is_pointer && !points_to_whole_variable
            },
        ),
        Statement::Block(body) => in_block(body),
        Statement::If { accept, reject, .. } => in_block(accept) || in_block(reject),
        Statement::Switch { cases, .. } => cases.iter().any(|case| in_block(&case.body)),
        Statement::Loop {
            body, continuing, ..
        } => in_block(body) || in_block(continuing),
        // Listed rather than `_`, though naga's enum is foreign: a statement holding a block, added
        // by a wgpu upgrade, must fail to compile here instead of hiding calls from the check.
        Statement::Emit(_)
        | Statement::Break
        | Statement::Continue
        | Statement::Return { .. }
        | Statement::Kill
        | Statement::ControlBarrier(_)
        | Statement::MemoryBarrier(_)
        | Statement::Store { .. }
        | Statement::ImageStore { .. }
        | Statement::Atomic { .. }
        | Statement::ImageAtomic { .. }
        | Statement::WorkGroupUniformLoad { .. }
        | Statement::RayQuery { .. }
        | Statement::RayPipelineFunction(_)
        | Statement::SubgroupBallot { .. }
        | Statement::SubgroupGather { .. }
        | Statement::SubgroupCollectiveOperation { .. }
        | Statement::CooperativeStore { .. } => false,
    })
}

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod tests {
    use super::*;

    fn passes_pointer_into_part_of_variable(wgsl: &str) -> bool {
        let module = wgpu::naga::front::wgsl::parse_str(wgsl).unwrap();
        function_passing_pointer_into_part_of_variable(&module).is_some()
    }

    #[test]
    fn a_pointer_into_part_of_a_variable_is_found_wherever_the_call_is() {
        for call in [
            "write(&values[0]);",
            "write(&s.member);",
            "if true { loop { write(&values[1]); break; } }",
            "let p = &values[2]; write(p);",
        ] {
            assert!(passes_pointer_into_part_of_variable(&format!(
                "
struct S {{ member: f32 }}
fn write(p: ptr<function, f32>) {{ *p = 1.0; }}
@compute @workgroup_size(1)
fn main() {{
    var values: array<f32, 4>;
    var s: S;
    {call}
}}
"
            )));
        }
    }

    #[test]
    fn a_pointer_to_a_whole_variable_passes() {
        assert!(!passes_pointer_into_part_of_variable(
            "
var<private> global: f32;
fn write(p: ptr<function, f32>) { *p = 1.0; }
fn write_private(p: ptr<private, f32>) { *p = 1.0; }
fn forward(p: ptr<function, f32>) { write(p); }
@compute @workgroup_size(1)
fn main() {
    var local: f32;
    write(&local);
    forward(&local);
    write_private(&global);
}
"
        ));
    }
}
