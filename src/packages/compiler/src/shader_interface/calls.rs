use naga::{Block, Expression, Function, Handle, Module, Statement};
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
    for_each_call(block, &mut |function, _| {
        if seen.insert(function) {
            called.push(function);
            add_called(module, &module.functions[function].body, seen, called);
        }
    });
}

/// Calls `callback` with each function `block` calls and its arguments, in the blocks it holds
/// too, but not in the functions it calls.
pub(crate) fn for_each_call(
    block: &Block,
    callback: &mut impl FnMut(Handle<Function>, &[Handle<Expression>]),
) {
    for statement in block.iter() {
        match statement {
            Statement::Call {
                function,
                arguments,
                ..
            } => callback(*function, arguments),
            Statement::Block(inner) => for_each_call(inner, callback),
            Statement::If { accept, reject, .. } => {
                for_each_call(accept, callback);
                for_each_call(reject, callback);
            }
            Statement::Switch { cases, .. } => {
                for case in cases {
                    for_each_call(&case.body, callback);
                }
            }
            Statement::Loop {
                body, continuing, ..
            } => {
                for_each_call(body, callback);
                for_each_call(continuing, callback);
            }
            _ => {}
        }
    }
}
