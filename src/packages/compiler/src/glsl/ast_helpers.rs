//! Generic GLSL AST queries, reusable on GLSL from any source (not specific to ISF or
//! the foreign-GLSL fixes).

use super::ast::{self, ast as glsl_ast, Host as _, Visit, Visitor};

/// Check if the GLSL declares any varyings - global `in`/`out`/`varying`/`attribute`
/// declarations. Used to require a vertex shader when a fragment shader has varyings.
pub fn has_varying_declarations(translation_unit: &ast::TranslationUnit) -> bool {
    struct Detect {
        found: bool,
    }
    impl Visitor for Detect {
        fn visit_declaration(&mut self, declaration: &glsl_ast::Declaration) -> Visit {
            if let glsl_ast::DeclarationData::InitDeclaratorList(list) = &declaration.content
                && let Some(qualifier) = &list.content.head.content.ty.content.qualifier
                && qualifier
                    .content
                    .qualifiers
                    .iter()
                    .any(|spec| is_varying_storage(&spec.content))
            {
                self.found = true;
            }
            Visit::Children
        }
    }

    let mut detect = Detect { found: false };
    translation_unit.visit(&mut detect);
    detect.found
}

/// True if `spec` is a varying storage qualifier (`in`/`out`/`varying`/`attribute`).
pub fn is_varying_storage(spec: &glsl_ast::TypeQualifierSpecData) -> bool {
    use glsl_ast::{StorageQualifierData as Storage, TypeQualifierSpecData as Spec};
    matches!(
        spec,
        Spec::Storage(storage)
            if matches!(
                storage.content,
                Storage::In | Storage::Out | Storage::Varying | Storage::Attribute
            )
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detects_varying(code: &str) -> bool {
        has_varying_declarations(&ast::parse(code).unwrap())
    }

    #[test]
    fn has_varying_declarations_detects_in_keyword() {
        assert!(detects_varying("in vec2 uv;"));
    }

    #[test]
    fn has_varying_declarations_detects_varying_keyword() {
        assert!(detects_varying("varying vec2 uv;"));
    }

    #[test]
    fn has_varying_declarations_returns_false_for_no_varying() {
        assert!(!detects_varying("uniform vec4 foo;"));
        assert!(!detects_varying("void main() { }"));
    }
}
