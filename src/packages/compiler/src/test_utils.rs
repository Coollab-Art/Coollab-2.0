//! The compiler run as the app runs it - in a task, its callees in tasks of
//! their own - for a test, which runs outside any.

use crate::data_graph::ErasedDataNode;
use crate::ir::IrGraph;
use runtime::operations::Module;
use std::sync::LazyLock;
use tasks::{Config, Tasks};
use utils::{Error, Result};

/// Shared by every test: a worker blocked in `run_and_wait` is never one of
/// these.
static TASKS: LazyLock<Tasks> = LazyLock::new(|| {
    Tasks::new(Config {
        worker_stack_size: Some(glsl_utils::NAGA_STACK_SIZE),
        ..Config::default()
    })
    .unwrap()
});

/// `crate::ir::codegen`, its warnings dropped.
pub(crate) fn codegen_blocking(graph: &IrGraph) -> Result<Module> {
    let graph = graph.clone();
    TASKS.run_and_wait("codegen", |task| async move {
        Ok(crate::ir::codegen(&graph, &task).await?.0)
    })
}

/// What `crate::ir::codegen` warns about.
pub(crate) fn codegen_with_warnings(graph: &IrGraph) -> Result<Vec<Error>> {
    let graph = graph.clone();
    TASKS.run_and_wait("codegen", |task| async move {
        Ok(crate::ir::codegen(&graph, &task).await?.1)
    })
}

/// `crate::compile`, its warnings dropped.
pub(crate) fn compile_blocking(node: Box<dyn ErasedDataNode>) -> Result<Module> {
    TASKS.run_and_wait("compile", |task| async move {
        Ok(crate::compile(node, &task).await?.0)
    })
}
