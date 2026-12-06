//! The compiler run as the app runs it - in a task, its callees in tasks of
//! their own - for a test, which runs outside any.

use crate::compile::compile_expanded;
use crate::hir_graph::{ErasedHirNode, TypedHirNode};
use crate::ir::{HirParameterDyn, IrGraph, ValueFunctionType};
use crate::pin::OutputPin;
use crate::{RoleProducers, compile_root, compile_unit, connect_role_inputs};
use runtime::operations::Executable;
use runtime::operations::prelude::{DataType, DtyImageSize};
use slots::{Encoding, Form, InheritedRole, Parameter, Parameters, Role, ValueType};
use std::sync::LazyLock;
use tasks::{Config, Tasks};
use utils::{Error, Result};

/// Shared by every test: a worker blocked in `run_and_wait` is never one of
/// these.
static TASKS: LazyLock<Tasks> = LazyLock::new(|| {
    Tasks::new(Config {
        worker_stack_size: Some(shader_utils::NAGA_STACK_SIZE),
        ..Config::default()
    })
    .unwrap()
});

/// An expanded graph compiled as `compile_unit` compiles it past its
/// expansion - its conversions inserted, then codegen - its warnings
/// dropped.
pub(crate) fn codegen_blocking(graph: &IrGraph) -> Result<Executable> {
    let graph = graph.clone();
    TASKS.run_and_wait("codegen", |task| async move {
        Ok(compile_expanded(graph, &task).await?.0)
    })
}

/// What compiling an expanded graph (`codegen_blocking`) warns about.
pub(crate) fn codegen_with_warnings(graph: &IrGraph) -> Result<Vec<Error>> {
    let graph = graph.clone();
    TASKS.run_and_wait("codegen", |task| async move {
        Ok(compile_expanded(graph, &task).await?.1)
    })
}

/// [`compile_unit`], its warnings dropped.
pub(crate) fn compile_blocking(node: Box<dyn ErasedHirNode>) -> Result<Executable> {
    TASKS.run_and_wait("compile", |task| async move {
        Ok(compile_unit(node, &task).await?.0)
    })
}

/// [`compile_root`], its warnings dropped.
pub(crate) fn compile_root_blocking(node: Box<dyn ErasedHirNode>) -> Result<Executable> {
    TASKS.run_and_wait("compile", |task| async move {
        Ok(compile_root(node, &task).await?.0)
    })
}

/// Whether `executable`'s entry function takes a parameter playing `role`.
pub(crate) fn reads_role(executable: &Executable, role: InheritedRole) -> bool {
    (executable.entry_function().code.parameters.values())
        .any(|parameter| parameter.role == Some(Role::Inherited(role.clone())))
}

/// A function of one `parameter`, `t`, computing `encoding`.
pub(crate) fn function_of_one(parameter: ValueType, encoding: Encoding) -> ValueFunctionType {
    ValueFunctionType {
        encoding,
        form: Form::Function {
            parameters: Parameters::new(vec![Parameter {
                id: "t".into(),
                value_type: parameter,
            }])
            .unwrap(),
        },
    }
}

impl IrGraph {
    /// The unit's render size, as its parameter 0: for a test graph with no
    /// other parameter.
    pub(crate) fn test_render_size_parameter(&mut self) -> OutputPin<DtyImageSize> {
        let role = Role::Inherited(InheritedRole::render_size());
        let parameter = HirParameterDyn::new(0, DataType::IMAGE_SIZE).with_role(role);
        OutputPin::new(self.add_node(parameter).address)
    }

    /// `node`, its render-size pins plugged into the unit's render size
    /// first, as a `HirGraph` forwards them.
    pub(crate) fn add_forwarding<N: TypedHirNode>(&mut self, mut node: N) -> N::Outputs {
        let producers = RoleProducers::new().with(
            InheritedRole::render_size(),
            self.test_render_size_parameter(),
        );
        connect_role_inputs(&mut node, |role| producers.producer_of(role)).unwrap();
        self.add_node(node)
    }
}
