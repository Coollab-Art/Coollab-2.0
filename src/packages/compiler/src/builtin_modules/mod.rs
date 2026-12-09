//! The package `builtin`: the compiler's own WGSL modules, which its code and a Brick import as
//! any other, and which no library holds - a file, or written for the code importing it
//! (`builtin::mix`). See `273-WGSL Composer.md`.

mod mix;

pub(crate) use mix::MIX_SPACE_FUNCTION;

use crate::{GenericBindings, ModulePath};
use mix::{MIX_MODULE, mix_module_wgsl};
use std::sync::Arc;
use utils::Result;

/// The package of the compiler's own modules.
pub(crate) const BUILTIN_PACKAGE: &str = "builtin";

/// A module of `builtin`.
enum BuiltinModule {
    /// The same text for every importer.
    File(&'static str),
    /// Written for the bindings of the code importing it.
    Written(fn(&GenericBindings) -> Result<String>),
}

/// Each module, by its path in the package.
const MODULES: &[(&str, BuiltinModule)] = &[
    (
        "antialias",
        BuiltinModule::File(include_str!("antialias.wgsl")),
    ),
    (
        "footprint",
        BuiltinModule::File(include_str!("footprint.wgsl")),
    ),
    ("random", BuiltinModule::File(include_str!("random.wgsl"))),
    (
        MIX_MODULE,
        BuiltinModule::Written(|bindings| mix_module_wgsl(bindings.computes.as_ref())),
    ),
];

/// The name of each module of `builtin`, its path in the package.
pub(crate) fn builtin_module_names() -> impl Iterator<Item = &'static str> {
    MODULES.iter().map(|(name, _)| *name)
}

/// Whether `path` is of the package `builtin`, which resolves only to [`builtin_module`].
pub(crate) fn is_builtin(path: &ModulePath) -> bool {
    path.package() == BUILTIN_PACKAGE
}

/// Whether `path` names `builtin::mix`, which calls its importer's [`MIX_SPACE_FUNCTION`].
pub(crate) fn is_mix_module(path: &ModulePath) -> bool {
    matches!(path.segments(), [package, module] if package == BUILTIN_PACKAGE && module == MIX_MODULE)
}

/// Whether `path` names a module of `builtin` written the same for every importer, which a
/// shader then holds once whatever imports it.
pub(crate) fn is_the_same_for_every_importer(path: &ModulePath) -> bool {
    matches!(find(path), Some(BuiltinModule::File(_)))
}

/// The WGSL of the module at `path`, a path of `builtin` ([`is_builtin`]), for code bound as
/// `bindings`; `None` for a path naming none. An error where the code it is written for cannot
/// import it.
pub(crate) fn builtin_module(
    path: &ModulePath,
    bindings: &GenericBindings,
) -> Result<Option<Arc<str>>> {
    Ok(match find(path) {
        Some(BuiltinModule::File(wgsl)) => Some(Arc::from(*wgsl)),
        Some(BuiltinModule::Written(write)) => Some(Arc::from(write(bindings)?)),
        None => None,
    })
}

/// The module of `builtin` at `path`.
fn find(path: &ModulePath) -> Option<&'static BuiltinModule> {
    let [package, module] = path.segments() else {
        return None;
    };
    (package == BUILTIN_PACKAGE)
        .then(|| MODULES.iter().find(|(name, _)| name == module))
        .flatten()
        .map(|(_, builtin)| builtin)
}

#[cfg(test)]
mod tests {
    use crate::gpu_helpers::reference_footprint;
    use naga::{Expression, Handle, Literal, Module};

    /// `builtin::footprint` starts as one pixel of the reference frame, the value the CPU
    /// computes.
    #[test]
    fn the_footprint_starts_as_one_pixel_of_the_reference_frame() {
        let module = naga::front::wgsl::parse_str(include_str!("footprint.wgsl")).unwrap();
        let (_, footprint) = (module.global_variables.iter())
            .find(|(_, global)| global.name.as_deref() == Some("footprint_of_the_entry"))
            .unwrap();
        let components = constant_f32s(&module, footprint.init.unwrap());
        #[expect(clippy::cast_possible_truncation, reason = "the shader holds an f32")]
        let pixel = reference_footprint() as f32;
        assert_eq!(components, [pixel, pixel]);
    }

    /// The f32s of `expression`, a constant naga evaluated, component by component.
    fn constant_f32s(module: &Module, expression: Handle<Expression>) -> Vec<f32> {
        match &module.global_expressions[expression] {
            Expression::Literal(Literal::F32(value)) => vec![*value],
            Expression::Splat { size, value } => {
                vec![constant_f32s(module, *value)[0]; *size as usize]
            }
            Expression::Compose { components, .. } => (components.iter())
                .flat_map(|component| constant_f32s(module, *component))
                .collect(),
            other => panic!("not a constant of f32s: {other:?}"),
        }
    }
}
