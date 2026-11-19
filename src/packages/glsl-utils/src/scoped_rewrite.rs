//! Identifier rewriting that respects GLSL lexical scope.

use crate::ast::{self, Visit, VisitorMut, ast as glsl_ast};
use std::collections::HashSet;

/// Replaces bare variable references, skipping any name a declaration in scope owns: `rewrite`
/// receives each unshadowed identifier and returns its replacement, or `None` to leave it alone.
///
/// A node kind this walk fails to reach leaves its identifiers un-rewritten, which downstream naga
/// reports as an unknown identifier rather than mis-compiling. See
/// `167-Sampler Alias Scope Resolution.md`.
pub fn rewrite_unshadowed_variables(
    translation_unit: &mut ast::TranslationUnit,
    initializer_scope: InitializerScope,
    rewrite: impl FnMut(&str) -> Option<glsl_ast::Expr>,
) {
    ScopedRewrite {
        frames: Vec::new(),
        initializer_scope,
        rewrite,
    }
    .walk_translation_unit(translation_unit);
}

/// The names of the variables `translation_unit` reads that no declaration in scope owns: the
/// ones its host has to provide (a builtin uniform like `TIME`), as GLSL scoping resolves them.
pub fn unshadowed_variables_read(translation_unit: &ast::TranslationUnit) -> HashSet<String> {
    let mut read = HashSet::new();
    // The walk is the rewrite's, which needs the tree mutable: it walks a copy, rewriting nothing.
    rewrite_unshadowed_variables(
        &mut translation_unit.clone(),
        InitializerScope::IncludesDeclaredNames,
        |name| {
            if !read.contains(name) {
                read.insert(name.to_owned());
            }
            None
        },
    );
    read
}

/// Whether a declaration's own names are in scope inside its initializer. The two only differ for
/// a declaration that mentions the name it declares, as in `vec4 img = f(img)`.
pub enum InitializerScope {
    /// The enclosing scope only, so that `img` is offered to `rewrite`. What a caller rewriting
    /// preprocessor-style names wants: the macro pasted the name in before any GLSL scoping
    /// applied, so it cannot refer to the variable being declared.
    ExcludesDeclaredNames,
    /// Strict GLSL, where a declared name is visible in its own initializer, so that `img` is
    /// treated as shadowed. What `unshadowed_variables_read` wants: the names the shader itself
    /// resolves to its host's.
    IncludesDeclaredNames,
}

/// glsl-lang's visitors are pre-order only, with no exit hook to pop a scope on, so the statement
/// skeleton is walked by hand. Expressions go back through a plain `VisitorMut`, which is exact
/// rather than approximate: a GLSL expression can never introduce a declaration, so the scope
/// cannot change while descending one.
struct ScopedRewrite<F> {
    /// One frame per open scope; a name present in any frame is shadowed.
    frames: Vec<HashSet<String>>,
    initializer_scope: InitializerScope,
    rewrite: F,
}

impl<F: FnMut(&str) -> Option<glsl_ast::Expr>> ScopedRewrite<F> {
    fn walk_translation_unit(&mut self, translation_unit: &mut ast::TranslationUnit) {
        self.frames.push(HashSet::new()); // globals
        for external_declaration in &mut translation_unit.0 {
            match &mut external_declaration.content {
                glsl_ast::ExternalDeclarationData::Declaration(declaration) => {
                    self.walk_declaration(declaration);
                }
                glsl_ast::ExternalDeclarationData::FunctionDefinition(function) => {
                    self.walk_function_definition(function);
                }
                // Directives are already resolved by the preprocessor. See `79-GLSL AST.md`.
                glsl_ast::ExternalDeclarationData::Preprocessor(_) => {}
            }
        }
        self.frames.pop();
    }

    fn walk_function_definition(&mut self, function: &mut glsl_ast::FunctionDefinition) {
        let prototype = &mut function.content.prototype;
        let parameters = prototype
            .content
            .parameters
            .iter()
            .filter_map(|parameter| match &parameter.content {
                glsl_ast::FunctionParameterDeclarationData::Named(_, declarator) => {
                    Some(identifier_name(&declarator.content.ident.content.ident))
                }
                // `Unnamed` declares nothing.
                glsl_ast::FunctionParameterDeclarationData::Unnamed(..) => None,
            })
            .collect();
        // Array sizes in the prototype are ordinary expressions of the enclosing scope.
        self.rewrite_in(prototype);
        // Parameters and the body's top-level locals share one scope, as GLSL says they do.
        self.frames.push(parameters);
        self.walk_statements(&mut function.content.statement.content.statement_list);
        self.frames.pop();
    }

    fn walk_statements(&mut self, statements: &mut [glsl_ast::Statement]) {
        // In order, declaring as we pass. GLSL has no hoisting, so collecting a block's
        // declarations up front would wrongly shadow the uses above them.
        for statement in statements {
            self.walk_statement(statement);
        }
    }

    fn walk_statement(&mut self, statement: &mut glsl_ast::Statement) {
        use glsl_ast::StatementData as Statement;
        match &mut statement.content {
            Statement::Declaration(declaration) => self.walk_declaration(declaration),
            Statement::Expression(expression) => self.rewrite_in(expression),
            Statement::Selection(selection) => {
                self.rewrite_in(&mut selection.content.cond);
                match &mut selection.content.rest.content {
                    glsl_ast::SelectionRestStatementData::Statement(body) => {
                        self.walk_scoped_statement(body);
                    }
                    glsl_ast::SelectionRestStatementData::Else(body, else_body) => {
                        self.walk_scoped_statement(body);
                        self.walk_scoped_statement(else_body);
                    }
                }
            }
            Statement::Switch(switch) => {
                self.rewrite_in(&mut switch.content.head);
                // The whole switch body is one scope, cases included.
                self.walk_scope(&mut switch.content.body);
            }
            Statement::CaseLabel(label) => match &mut label.content {
                glsl_ast::CaseLabelData::Case(expr) => self.rewrite_in(expr),
                glsl_ast::CaseLabelData::Def => {}
            },
            Statement::Iteration(iteration) => self.walk_iteration(iteration),
            Statement::Jump(jump) => match &mut jump.content {
                glsl_ast::JumpStatementData::Return(expr) => self.rewrite_in(expr),
                glsl_ast::JumpStatementData::Continue
                | glsl_ast::JumpStatementData::Break
                | glsl_ast::JumpStatementData::Discard => {}
            },
            Statement::Compound(compound) => self.walk_scope(&mut compound.content.statement_list),
        }
    }

    fn walk_iteration(&mut self, iteration: &mut glsl_ast::IterationStatement) {
        use glsl_ast::IterationStatementData as Iteration;
        // One frame around the whole loop, so a variable its header declares covers the body too.
        self.frames.push(HashSet::new());
        match &mut iteration.content {
            Iteration::While(condition, body) => {
                self.walk_condition(condition);
                self.walk_scoped_statement(body);
            }
            Iteration::DoWhile(body, condition) => {
                self.walk_scoped_statement(body);
                self.rewrite_in(condition);
            }
            Iteration::For(init, rest, body) => {
                match &mut init.content {
                    glsl_ast::ForInitStatementData::Declaration(declaration) => {
                        self.walk_declaration(declaration);
                    }
                    glsl_ast::ForInitStatementData::Expression(expr) => self.rewrite_in(expr),
                }
                if let Some(condition) = &mut rest.content.condition {
                    self.walk_condition(condition);
                }
                self.rewrite_in(&mut rest.content.post_expr);
                self.walk_scoped_statement(body);
            }
        }
        self.frames.pop();
    }

    fn walk_condition(&mut self, condition: &mut glsl_ast::Condition) {
        match &mut condition.content {
            glsl_ast::ConditionData::Expr(expr) => self.rewrite_in(expr),
            // `while (vec4 pixel = next())` declares into the loop's scope.
            glsl_ast::ConditionData::Assignment(ty, identifier, initializer) => {
                self.rewrite_in(ty);
                self.rewrite_in(initializer);
                self.declare(identifier_name(identifier));
            }
        }
    }

    fn walk_declaration(&mut self, declaration: &mut glsl_ast::Declaration) {
        match self.initializer_scope {
            InitializerScope::ExcludesDeclaredNames => {
                self.rewrite_in(declaration);
                self.declare_all(declaration);
            }
            InitializerScope::IncludesDeclaredNames => {
                self.declare_all(declaration);
                self.rewrite_in(declaration);
            }
        }
    }

    fn declare_all(&mut self, declaration: &glsl_ast::Declaration) {
        for name in declared_names(declaration) {
            self.declare(name);
        }
    }

    /// A branch or loop body, which is its own scope even without braces (`if (c) vec4 img;`).
    fn walk_scoped_statement(&mut self, statement: &mut glsl_ast::Statement) {
        // A braced body arrives as a `Compound` and gets a second, empty frame. Harmless:
        // shadowing is looked up across every frame.
        self.walk_scope(std::slice::from_mut(statement));
    }

    fn walk_scope(&mut self, statements: &mut [glsl_ast::Statement]) {
        self.frames.push(HashSet::new());
        self.walk_statements(statements);
        self.frames.pop();
    }

    fn declare(&mut self, name: String) {
        if let Some(frame) = self.frames.last_mut() {
            frame.insert(name);
        }
    }

    fn replacement(&mut self, name: &str) -> Option<glsl_ast::Expr> {
        if self.frames.iter().any(|frame| frame.contains(name)) {
            return None;
        }
        (self.rewrite)(name)
    }

    /// Sound for any subtree that holds no statements, since only a statement can declare a name.
    fn rewrite_in<T: ast::HostMut>(&mut self, node: &mut T) {
        struct RewriteVariables<'a, F> {
            scopes: &'a mut ScopedRewrite<F>,
        }
        impl<F: FnMut(&str) -> Option<glsl_ast::Expr>> VisitorMut for RewriteVariables<'_, F> {
            fn visit_expr(&mut self, expr: &mut glsl_ast::Expr) -> Visit {
                // Resolved before the rewrite, so the immutable borrow of `expr` ends first.
                let replacement = match &expr.content {
                    glsl_ast::ExprData::Variable(identifier) => {
                        self.scopes.replacement(identifier.content.0.as_str())
                    }
                    _ => None,
                };
                if let Some(replacement) = replacement {
                    *expr = replacement;
                }
                // A replacement naming itself would loop forever; callers don't, and descending
                // is what reaches the arguments of the surrounding call.
                Visit::Children
            }
        }
        node.visit_mut(&mut RewriteVariables { scopes: self });
    }
}

/// The names a declaration brings into scope. `float a, b;` declares both, and a named
/// `struct S { ... }` declares `S` - a rewrite pasted where a type name was expected breaks just
/// as badly as one pasted onto a swizzle.
fn declared_names(declaration: &glsl_ast::Declaration) -> Vec<String> {
    match &declaration.content {
        glsl_ast::DeclarationData::InitDeclaratorList(list) => {
            let head = &list.content.head.content;
            let mut names: Vec<String> = head.name.iter().map(identifier_name).collect();
            names.extend(
                list.content
                    .tail
                    .iter()
                    .map(|declarator| identifier_name(&declarator.content.ident.content.ident)),
            );
            if let glsl_ast::TypeSpecifierNonArrayData::Struct(structure) =
                &head.ty.content.ty.content.ty.content
                && let Some(type_name) = &structure.content.name
            {
                names.push(type_name.content.0.as_str().to_owned());
            }
            names
        }
        // An interface block's instance name (`uniform Foo { ... } instance;`) is a variable.
        glsl_ast::DeclarationData::Block(block) => block
            .content
            .identifier
            .iter()
            .map(|instance| identifier_name(&instance.content.ident))
            .collect(),
        // Function prototypes, `precision`, `invariant` and bare qualifiers declare no variable
        // (a function name can only appear as a call, which is never a bare variable).
        _ => Vec::new(),
    }
}

fn identifier_name(identifier: &glsl_ast::Identifier) -> String {
    identifier.content.0.as_str().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Replaces every *unshadowed* `img` with `HIT`, so the emitted code shows which occurrences
    /// resolved to the outer name and which to a declaration.
    fn rewrite_img_with(code: &str, initializer_scope: InitializerScope) -> String {
        let mut translation_unit = ast::parse(code).unwrap();
        rewrite_unshadowed_variables(&mut translation_unit, initializer_scope, |name| {
            (name == "img").then(|| ast::variable("HIT"))
        });
        ast::emit(&translation_unit)
    }

    /// Every scope rule below holds under either `InitializerScope`, so they share one - only
    /// the two `*_declarations_own_initializer` tests distinguish them.
    fn rewrite_img(code: &str) -> String {
        rewrite_img_with(code, InitializerScope::ExcludesDeclaredNames)
    }

    fn rewrite_img_body(body: &str) -> String {
        rewrite_img(&format!("void main() {{ {body} }}"))
    }

    #[test]
    fn an_undeclared_name_is_rewritten() {
        assert!(rewrite_img_body("vec4 c = f(img);").contains("f(HIT)"));
    }

    /// The case no name-list filter can express: one name needs rewriting in one function and must
    /// be left alone in another, so the decision is per occurrence rather than per name.
    #[test]
    fn shadowed_in_one_function_and_free_in_another() {
        let result = rewrite_img(
            r"vec4 shadows() { vec4 img = vec4(0.); return vec4(img.x); }
          void main() { gl_FragColor = f(img); }",
        );
        assert!(result.contains("img.x"), "{result}");
        assert!(result.contains("f(HIT)"), "{result}");
    }

    /// GLSL has no hoisting, so a use *above* a shadowing declaration still refers to the outer
    /// name. Collecting a block's declarations before walking it would get this backwards.
    #[test]
    fn a_use_above_a_shadowing_declaration_is_still_rewritten() {
        let result = rewrite_img_body(
            r"vec4 a = f(img);
          vec4 img = vec4(0.);
          float x = img.x;",
        );
        assert!(result.contains("f(HIT)"), "{result}");
        assert!(result.contains("img.x"), "{result}");
    }

    #[test]
    fn excludes_declared_names_rewrites_a_declarations_own_initializer() {
        let result = rewrite_img_with(
            "void main() { vec4 img = f(img); }",
            InitializerScope::ExcludesDeclaredNames,
        );
        assert!(result.contains("f(HIT)"), "{result}");
    }

    #[test]
    fn includes_declared_names_shadows_a_declarations_own_initializer() {
        let result = rewrite_img_with(
            "void main() { vec4 img = f(img); }",
            InitializerScope::IncludesDeclaredNames,
        );
        assert!(result.contains("f(img)"), "{result}");
        assert!(!result.contains("HIT"), "{result}");
    }

    #[test]
    fn a_declaration_shadows_only_within_its_block() {
        let result = rewrite_img_body(
            r"{ vec4 img; float y = img.x; }
          float z = f(img);",
        );
        assert!(result.contains("img.x"), "{result}");
        assert!(result.contains("f(HIT)"), "{result}");
    }

    #[test]
    fn a_parameter_shadows_only_within_its_function() {
        let result = rewrite_img(
            r"vec4 shadows(vec4 img) { return vec4(img.x); }
          void main() { gl_FragColor = f(img); }",
        );
        assert!(result.contains("img.x"), "{result}");
        assert!(result.contains("f(HIT)"), "{result}");
    }

    #[test]
    fn a_for_initializer_shadows_only_within_its_loop() {
        let result = rewrite_img_body(
            r"for (int img = 0; img < 2; img++) { float y = float(img); }
          float z = f(img);",
        );
        assert!(result.contains("float(img)"), "{result}");
        assert!(result.contains("f(HIT)"), "{result}");
    }

    #[test]
    fn a_global_shadows_everywhere() {
        let result = rewrite_img(
            r"vec4 img;
          void main() { gl_FragColor = vec4(img.x); }",
        );
        assert!(result.contains("img.x"), "{result}");
        assert!(!result.contains("HIT"), "{result}");
    }

    /// A builtin the shader reads is one its host must provide, unless the shader declares that
    /// name itself; comments are no reads.
    #[test]
    fn the_variables_read_are_the_unshadowed_ones() {
        let code = r"float local() { float TIME = 1.; return TIME; }
          void main() { float x = TIMEDELTA + DATE.x; } // FRAMEINDEX";
        let read = unshadowed_variables_read(&ast::parse(code).unwrap());
        assert!(
            read.contains("TIMEDELTA") && read.contains("DATE"),
            "{read:?}"
        );
        assert!(
            !read.contains("TIME") && !read.contains("FRAMEINDEX"),
            "{read:?}"
        );
        assert!(!read.contains("x"), "a swizzle is not a variable: {read:?}");
    }

    #[test]
    fn a_second_name_on_one_declaration_line_shadows_too() {
        // `vec4 a, img;` declares both - the `tail` of the declarator list, not just its head.
        let result = rewrite_img_body(
            r"vec4 a, img;
          float x = img.x;",
        );
        assert!(result.contains("img.x"), "{result}");
        assert!(!result.contains("HIT"), "{result}");
    }
}
