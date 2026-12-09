//! The package `builtin`: the compiler's own WGSL modules, which its code and a Brick import as
//! any other, and which no library holds. See `273-WGSL Composer.md`.

use crate::ModulePath;

/// The package of the compiler's own modules.
pub(crate) const BUILTIN_PACKAGE: &str = "builtin";

/// Each module, by its path in the package.
const MODULES: &[(&str, &str)] = &[
    ("antialias", include_str!("antialias.wgsl")),
    ("footprint", include_str!("footprint.wgsl")),
    ("random", include_str!("random.wgsl")),
];

/// The name of each module of `builtin`, its path in the package.
pub(crate) fn builtin_module_names() -> impl Iterator<Item = &'static str> {
    MODULES.iter().map(|(name, _)| *name)
}

/// Whether `path` is of the package `builtin`, which resolves only to [`builtin_module`].
pub(crate) fn is_builtin(path: &ModulePath) -> bool {
    path.package() == BUILTIN_PACKAGE
}

/// The WGSL of the module at `path`, a path of `builtin` ([`is_builtin`]); `None` for a path
/// naming none.
pub(crate) fn builtin_module(path: &ModulePath) -> Option<&'static str> {
    let [_, module] = path.segments() else {
        return None;
    };
    (MODULES.iter())
        .find(|(name, _)| name == module)
        .map(|(_, wgsl)| *wgsl)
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
