//! The compiler run as the app runs it - in a task, its callees in tasks of
//! their own - for a test, which runs outside any.

use crate::data_graph::ErasedDataNode;
use crate::ir::{DtnParameterDyn, IrGraph};
use crate::pin::OutputPin;
use runtime::operations::Module;
use runtime::operations::prelude::{DataType, DtyImageSize};
use slots::Role;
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
        Ok(crate::ir::codegen(graph, &task).await?.0)
    })
}

/// What `crate::ir::codegen` warns about.
pub(crate) fn codegen_with_warnings(graph: &IrGraph) -> Result<Vec<Error>> {
    let graph = graph.clone();
    TASKS.run_and_wait("codegen", |task| async move {
        Ok(crate::ir::codegen(graph, &task).await?.1)
    })
}

/// `crate::compile`, its warnings dropped.
pub(crate) fn compile_blocking(node: Box<dyn ErasedDataNode>) -> Result<Module> {
    TASKS.run_and_wait("compile", |task| async move {
        Ok(crate::compile(node, &task).await?.0)
    })
}

impl IrGraph {
    /// The unit's render size, as its parameter 0: for a test graph with no
    /// other parameter.
    pub(crate) fn render_size(&mut self) -> OutputPin<DtyImageSize> {
        let role = Role::RenderSize {
            for_outputs: Vec::new(),
        };
        let parameter = DtnParameterDyn::new(0, DataType::IMAGE_SIZE).with_role(role);
        OutputPin::new(self.add_node(parameter).address)
    }
}

impl IrGraph {
    /// `node`, its render-size pins plugged into the unit's render size
    /// first, as a `DataGraph` forwards them.
    pub(crate) fn add_forwarding<N: crate::data_graph::TypedDataNode>(
        &mut self,
        mut node: N,
    ) -> N::Outputs {
        let render_size = self.render_size();
        for pin in crate::data_graph::DataNode::input_pins_mut(&mut node) {
            if pin.from().is_none() && matches!(pin.role(), Some(Role::RenderSize { .. })) {
                pin.connect(render_size).unwrap();
            }
        }
        self.add_node(node)
    }
}
