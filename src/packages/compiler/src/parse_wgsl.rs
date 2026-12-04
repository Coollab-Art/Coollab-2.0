use naga::Module;
use naga::front::wgsl::parse_str;
use naga::valid::{CallError, EntryPointError, FunctionError, ModuleInfo, ValidationError};
use shader_utils::validator;
use utils::{Result, internal_error, user_error};

/// WGSL a user wrote, parsed and validated where it enters. Its errors are user errors whose
/// report quotes `source`'s lines, and what [`validator`] refuses because wgpu's own naga would
/// panic on it gets a fix (`304-Naga Pointer Arguments.md`).
pub(crate) fn parse_validated_wgsl(source: &str, what: &str) -> Result<(Module, ModuleInfo)> {
    utils::debug_assert_off_ui_thread("validating WGSL");
    parse_validated_wgsl_on_any_thread(source, what)
}

/// [`parse_validated_wgsl`], allowed on the UI thread: for a particle filter's condition alone
/// (`320-UI Thread Guard.md`).
// TODO(Tasks) A filter's condition is validated where a particle scene is derived
// (`ParticleScene::new` leaving out the filters that do not compile), on the UI thread: validate
// it on the compile's task instead, its UiNode saying why from there, then drop this.
pub(crate) fn parse_validated_wgsl_on_any_thread(
    source: &str,
    what: &str,
) -> Result<(Module, ModuleInfo)> {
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
/// validated GLSL - parsed for reflection (its bindings, its entry points), where a failure is a
/// bug. Not validated: what reaches wgpu is checked by the runtime's `create_shader_module`, and
/// wgpu validates it. A user's WGSL goes through [`parse_validated_wgsl`] first.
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

    /// The rule is written twice - in our naga fork's validator, refusing a user's code where it
    /// enters, and in the runtime, over wgpu's naga, refusing every module - so the two must agree.
    #[test]
    fn our_validator_and_the_runtime_check_refuse_the_same_calls() {
        for (call, crashes) in [
            ("write(&values[0]);", true),
            ("write(&s.member);", true),
            ("let p = &values[2]; write(p);", true),
            ("if true { loop { write(&values[1]); break; } }", true),
            ("write(&local);", false),
            ("forward(&local);", false),
            ("write_private(&global);", false),
        ] {
            let wgsl = format!(
                "
struct S {{ member: f32 }}
var<private> global: f32;
fn write(p: ptr<function, f32>) {{ *p = 1.0; }}
fn write_private(p: ptr<private, f32>) {{ *p = 1.0; }}
fn forward(p: ptr<function, f32>) {{ write(p); }}
@compute @workgroup_size(1)
fn main() {{
    var values: array<f32, 4>;
    var s: S;
    var local: f32;
    {call}
}}
"
            );
            assert_eq!(
                parse_validated_wgsl(&wgsl, "the shader").is_err(),
                crashes,
                "{call}"
            );
            assert_eq!(
                runtime::gpu::shader_module::verify_wgpu_naga_can_compile(&wgsl).is_err(),
                crashes,
                "{call}"
            );
        }
    }
}
