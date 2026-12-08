//! Generic GLSL AST queries, reusable on GLSL from any source (not specific to ISF or
//! the imported-GLSL fixes).

use crate::ast::{self, Host as _, Visit, Visitor, ast as glsl_ast};

/// Looks only at global declarations carrying an `in`/`out`/`varying`/`attribute`
/// qualifier.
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

pub(crate) fn is_varying_storage(spec: &glsl_ast::TypeQualifierSpecData) -> bool {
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
