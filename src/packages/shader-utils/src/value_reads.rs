//! A GL-hosted shader's reads of a single value input made calls to a function declared as a stub
//! ([`value_read_stub_glsl`]), which its host replaces by the code wired into the input - data
//! read as its uniform -, so a shader that cannot be a function of a position reads code as one
//! does: a single value of code called, a function of a 2D position read at the pixel it shades.

use slots::Form;
use utils::{Result, unsupported_error};

/// The GLSL declaring `name`, a function returning a `glsl_type` read as `form`, as a stub
/// returning anything. Of no argument for a single value; of `(vec2 pixel, vec2 size)` for a
/// function of a 2D position, read at `pixel`, the one the fragment stage shades - from its
/// image's top-left corner, `y` down, as `@builtin(position)` addresses it -, of an image of
/// `size` pixels. An unsupported error for any other form.
pub fn value_read_stub_glsl(name: &str, glsl_type: &str, form: &Form) -> Result<String> {
    let parameters = match form {
        Form::Value => "",
        form if form.is_function_of_a_position_2d() => "vec2 pixel, vec2 size",
        form => {
            return Err(unsupported_error!(
                "a shader cannot read a single value input as a {form:?}"
            ));
        }
    };
    Ok(format!(
        "{glsl_type} {name}({parameters}) {{ return {glsl_type}(0); }}\n"
    ))
}
