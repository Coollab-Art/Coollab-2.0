use naga::Module;
use naga::front::wgsl::parse_str;
use naga::valid::{CallError, EntryPointError, FunctionError, ModuleInfo, ValidationError};
use shader_utils::validator;
use utils::{Result, internal_error, user_error};

/// WGSL a user wrote, parsed and validated where it enters, naga's report showing `source`'s
/// lines: its errors are user errors, with a fix for what [`validator`] refuses so that wgpu's
/// own naga does not panic on it (`304-Naga Pointer Arguments.md`).
pub(crate) fn parse_validated_wgsl(source: &str, what: &str) -> Result<(Module, ModuleInfo)> {
    let does_not_compile = |report: String| user_error!("{what} does not compile:\n{report}");
    let module =
        parse_str(source).map_err(|error| does_not_compile(error.emit_to_string(source)))?;
    let info = validator().validate(&module).map_err(|error| {
        let refused = does_not_compile(error.emit_to_string(source));
        if is_pointer_argument_into_part_of_variable(error.as_inner()) {
            refused.fix(
                "copy that part into a local `var`, pass a pointer to the local, then copy it back",
            )
        } else {
            refused
        }
    })?;
    Ok((module, info))
}

/// WGSL our own code wrote - a built-in shader, a kernel we composed, a module we lowered from
/// validated GLSL - parsed to be read, where a failure is a bug. Not validated: what reaches wgpu
/// is checked by the runtime's `create_shader_module`, and wgpu validates it.
pub(crate) fn parse_wgsl_we_wrote(source: &str, what: &str) -> Result<Module> {
    parse_str(source).map_err(|error| {
        internal_error!(
            "{what}, which we wrote, does not compile:\n{}",
            error.emit_to_string(source)
        )
    })
}

fn is_pointer_argument_into_part_of_variable(error: &ValidationError) -> bool {
    let function_error = match error {
        ValidationError::Function { source, .. }
        | ValidationError::EntryPoint {
            source: EntryPointError::Function(source),
            ..
        } => source,
        _ => return false,
    };
    matches!(
        function_error,
        FunctionError::InvalidCall {
            error: CallError::ArgumentPointerIntoPartOfVariable { .. },
            ..
        }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pointer_argument_into_part_of_a_variable_is_refused_with_a_fix() {
        let error = parse_validated_wgsl(
            r"
fn write(p: ptr<function, f32>) { *p = 1.0; }

@compute @workgroup_size(1)
fn main() {
    var values: array<f32, 4>;
    write(&values[0]);
}
",
            "the shader",
        )
        .unwrap_err();
        assert!(!error.fixes().is_empty());
    }
}
