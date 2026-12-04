use naga::{Block, Function, Handle, Module, Statement};
use std::collections::HashSet;

/// The functions `function` calls, itself or through the functions it calls, each once, in the
/// order they are first called.
pub(crate) fn called_functions(module: &Module, function: &Function) -> Vec<Handle<Function>> {
    let mut called = Vec::new();
    add_called(module, &function.body, &mut HashSet::new(), &mut called);
    called
}

fn add_called(
    module: &Module,
    block: &Block,
    seen: &mut HashSet<Handle<Function>>,
    called: &mut Vec<Handle<Function>>,
) {
    for statement in block.iter() {
        match statement {
            Statement::Call { function, .. } => {
                if seen.insert(*function) {
                    called.push(*function);
                    add_called(module, &module.functions[*function].body, seen, called);
                }
            }
            Statement::Block(inner) => add_called(module, inner, seen, called),
            Statement::If { accept, reject, .. } => {
                add_called(module, accept, seen, called);
                add_called(module, reject, seen, called);
            }
            Statement::Switch { cases, .. } => {
                for case in cases {
                    add_called(module, &case.body, seen, called);
                }
            }
            Statement::Loop {
                body, continuing, ..
            } => {
                add_called(module, body, seen, called);
                add_called(module, continuing, seen, called);
            }
            _ => {}
        }
    }
}
