//! The one way a shader module is created: wgpu's own naga panics in its SPIR-V backend on some
//! WGSL its validator accepts, ending the app on Vulkan, so each module is parsed here with that
//! naga and refused first (`304-Naga Pointer Arguments.md`).

use utils::{Result, internal_error};

/// `wgsl` as a shader module, or an error where wgpu's naga would panic on it. Our WGSL only
/// reaches here, a user's having been validated where it entered, so a refusal is a bug.
pub fn create_shader_module(
    device: &wgpu::Device,
    label: &str,
    wgsl: &str,
) -> Result<wgpu::ShaderModule> {
    #[cfg(not(target_arch = "wasm32"))]
    let source = {
        let module = wgpu::naga::front::wgsl::parse_str(wgsl).map_err(|error| {
            internal_error!("{label} does not compile:\n{}", error.emit_to_string(wgsl))
        })?;
        if let Some(function) = pointer_argument_into_part_of_variable(&module) {
            return Err(internal_error!(
                "{label} passes a pointer into part of a variable to a function, in `{function}`, which crashes the Vulkan backend"
            ));
        }
        // Parsed once: wgpu takes the module rather than parsing the text again.
        wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(module))
    };
    // A browser's WebGPU compiles WGSL itself, refusing such a pointer as an error.
    #[cfg(target_arch = "wasm32")]
    let source = wgpu::ShaderSource::Wgsl(wgsl.into());

    #[expect(
        clippy::disallowed_methods,
        reason = "the one place a shader module is created"
    )]
    Ok(device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source,
    }))
}

/// The name of a function of `module` passing a function a pointer into part of a variable (an
/// array element, a struct member, a vector component) rather than to a whole variable, if any.
#[cfg(not(target_arch = "wasm32"))]
fn pointer_argument_into_part_of_variable(module: &wgpu::naga::Module) -> Option<String> {
    (module.functions.iter().map(|(_, function)| function))
        .chain(
            module
                .entry_points
                .iter()
                .map(|entry_point| &entry_point.function),
        )
        .find(|function| block_passes_part_of_variable(module, function, &function.body))
        .map(|function| function.name.clone().unwrap_or_default())
}

#[cfg(not(target_arch = "wasm32"))]
fn block_passes_part_of_variable(
    module: &wgpu::naga::Module,
    function: &wgpu::naga::Function,
    block: &wgpu::naga::Block,
) -> bool {
    use wgpu::naga::{Expression, Statement, TypeInner};
    let in_block = |block| block_passes_part_of_variable(module, function, block);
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
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn passes_part_of_variable(wgsl: &str) -> bool {
        let module = wgpu::naga::front::wgsl::parse_str(wgsl).unwrap();
        pointer_argument_into_part_of_variable(&module).is_some()
    }

    #[test]
    fn a_pointer_into_part_of_a_variable_is_found_wherever_the_call_is() {
        for call in [
            "write(&values[0]);",
            "write(&s.member);",
            "if true { loop { write(&values[1]); break; } }",
            "let p = &values[2]; write(p);",
        ] {
            assert!(passes_part_of_variable(&format!(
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
        assert!(!passes_part_of_variable(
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
