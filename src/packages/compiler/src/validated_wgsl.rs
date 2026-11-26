use glsl_utils::validator;
use naga::Module;
use naga::front::wgsl::parse_str;
use naga::valid::{CallError, EntryPointError, FunctionError, ModuleInfo, ValidationError};
use utils::{Result, ResultExt, user_error};

/// `source` parsed and validated, naga's report showing `source`'s lines: the check a WGSL module
/// passes before reaching wgpu, whose own naga would panic on some of what [`validator`] refuses
/// (`304-Naga Pointer Arguments.md`). Its errors are user errors; [`parse_wgsl_we_wrote`] is the
/// one for WGSL of our own.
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

/// [`parse_validated_wgsl`] for WGSL our own code wrote - a built-in shader, a kernel we composed,
/// a module we lowered from validated GLSL - where a failure is a bug. WGSL a user wrote is
/// validated where it enters, with [`parse_validated_wgsl`].
pub(crate) fn parse_wgsl_we_wrote(source: &str, what: &str) -> Result<Module> {
    parse_validated_wgsl(source, what)
        .map(|(module, _)| module)
        .internal_context("a shader we wrote does not compile")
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
