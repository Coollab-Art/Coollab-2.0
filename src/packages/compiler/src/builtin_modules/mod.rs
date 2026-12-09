//! The package `builtin`: the modules of WGSL the compiler writes once - helpers its own code calls,
//! which a Brick or a module imports as any other (`import builtin::antialias::antialiased_step;`).
//! They come with the compiler, so with the app's version: no library holds them, so a project
//! never copies one, and a user cannot edit one. The composer resolves a path of `builtin` to
//! them before any resolver its caller hands it, so a library or a project resolves them alike,
//! and nothing can shadow them. Each is written for no dimension and no encoding, so one shader
//! holds it once, whatever imports it: `builtin::footprint`'s variable is the one an entry point
//! sets. A prelude imports what its code calls without an import (`WgslComposer::new`). See
//! `273-WGSL Composer.md`.

use crate::ModulePath;

/// The package of the compiler's own modules.
pub const BUILTIN_PACKAGE: &str = "builtin";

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

/// The WGSL of the module of `builtin` at `path`; `None` for a path naming none.
pub(crate) fn builtin_module(path: &ModulePath) -> Option<&'static str> {
    let [package, module] = path.segments() else {
        return None;
    };
    (package == BUILTIN_PACKAGE)
        .then(|| (MODULES.iter()).find(|(name, _)| name == module))
        .flatten()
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
