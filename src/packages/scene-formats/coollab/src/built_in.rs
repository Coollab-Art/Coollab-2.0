//! Scenes defined in Rust, each a DataNode of `compiler` built against the
//! types its placement binds (Keep the first rows works on any Table): the
//! *built-in* format. Its source is a scene's id, which a project stores, and
//! [`built_in_scenes`] is every scene this build defines, which the library
//! lists. An id this build does not know - a project saved by a newer one -
//! is a scene that does not load, shown on the UiNodes placing it.

use compiler::data_graph::{DataGraph, DataNode, ErasedDataNode};
use compiler::table::DtnKeepFirstRows;
use scene_format::SceneFormat;
use serde::{Deserialize, Serialize};
use slots::{BoundTypes, Interface, Role, SlotId, SlotType};
use std::path::Path;
use tasks::TaskContext;
use utils::{Error, Result, internal_error, user_error};

/// A built-in scene, by its id ([`BuiltInScene::id`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct BuiltInSource {
    pub id: String,
}

/// A scene this build defines in Rust: what the library lists it as, its
/// interface, and the DataNode it is for a set of bound types.
pub struct BuiltInScene {
    /// What a project names it by: never changed once released, or the
    /// projects naming it no longer find it.
    pub id: &'static str,
    /// What the library and its UiNodes call it.
    pub label: &'static str,
    /// Where the library lists it.
    pub tab: &'static str,
    pub category: &'static str,
    interface: fn() -> Result<Interface>,
    /// Its input pins are named as the interface's inputs, its outputs in
    /// the interface's order.
    data_node: fn(&BoundTypes) -> Result<Box<dyn ErasedDataNode>>,
}

const BUILT_IN_SCENES: &[BuiltInScene] = &[BuiltInScene {
    id: "table.keep_first_rows",
    label: "Keep the first rows",
    tab: "Table",
    category: "Rows",
    interface: DtnKeepFirstRows::interface,
    data_node: keep_first_rows,
}];

pub fn built_in_scenes() -> &'static [BuiltInScene] {
    BUILT_IN_SCENES
}

impl BuiltInScene {
    pub fn interface(&self) -> Result<Interface> {
        (self.interface)()
    }

    /// What a project stores of it.
    pub fn source(&self) -> BuiltInSource {
        BuiltInSource {
            id: self.id.to_owned(),
        }
    }
}

impl BuiltInSource {
    /// The scene it names; an error when this build defines none of that id.
    pub fn scene(&self) -> Result<&'static BuiltInScene> {
        BUILT_IN_SCENES
            .iter()
            .find(|scene| scene.id == self.id)
            .ok_or_else(|| {
                user_error!("this version has no built-in node '{}'", self.id)
                    .fix("open the project with the version that saved it")
            })
    }
}

impl SceneFormat for BuiltInSource {
    /// A built-in scene is no file.
    fn recognizes(_: &Path) -> bool {
        false
    }

    fn read(path: &Path) -> Result<Self> {
        Err(internal_error!(
            "'{}' read as a built-in scene, which no file holds",
            path.display()
        ))
    }

    fn interface(&self) -> Result<(Interface, Vec<Error>)> {
        Ok((self.scene()?.interface()?, Vec::new()))
    }

    /// One parameter per input, each wired into the DataNode's input pin
    /// of its id; its outputs are the graph's.
    async fn build_graph(
        &self,
        scene_name: &str,
        bound_types: &BoundTypes,
        _: &TaskContext,
    ) -> Result<(DataGraph, Vec<Error>)> {
        let scene = self.scene()?;
        let interface = scene.interface()?;
        let mut graph = DataGraph::new();
        let (parameters, _) = graph.declare_parameters(&interface.inputs, bound_types)?;
        let mut node = (scene.data_node)(bound_types)?;
        node.set_label(scene_name.to_owned());
        // An input playing an inherited role is no parameter: the DataNode
        // asks its graph for that role itself.
        let positional = interface
            .inputs
            .iter()
            .filter(|input| !input.contract.role.as_ref().is_some_and(Role::is_inherited));
        for (input, parameter) in positional.zip(parameters) {
            node.input_pin(input.contract.id.as_str())?
                .connect(parameter)?;
        }
        let outputs = graph.add_erased_node(node);
        for (index, output) in interface.outputs.iter().enumerate() {
            graph.add_output(output.contract.id.as_str(), outputs.at(index)?);
        }
        Ok((graph, Vec::new()))
    }
}

/// `DtnKeepFirstRows`, for the Table its input `table` is bound to.
fn keep_first_rows(bound_types: &BoundTypes) -> Result<Box<dyn ErasedDataNode>> {
    let table = SlotId::new("table")?;
    let Some(SlotType::Bundle { bundle, .. }) = bound_types.type_of(&table) else {
        return Err(internal_error!(
            "the first rows are bound to no Table: {bound_types:?}"
        ));
    };
    Ok(Box::new(DtnKeepFirstRows::new(bundle.clone())?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use compiler::ir::DtnConstant;
    use compiler::table::DtnLoadCsv;
    use runtime::operations::UpdateRate;
    use scene_format::{CallableScene, SceneId};
    use slots::prelude::{IntegerValue, PathValue};
    use slots::{Bundle, Member};
    use std::collections::BTreeSet;
    use tasks::{Config, Tasks};

    /// A project names a built-in scene by its id: two sharing one would
    /// make it open as whichever comes first.
    #[test]
    fn every_built_in_scene_has_an_id_of_its_own() {
        let ids: BTreeSet<&str> = built_in_scenes().iter().map(|scene| scene.id).collect();
        assert_eq!(ids.len(), built_in_scenes().len());
    }

    #[test]
    fn an_id_this_build_does_not_know_does_not_load() {
        let unknown = BuiltInSource {
            id: "table.from_the_future".to_owned(),
        };
        assert!(unknown.interface().is_err());
    }

    /// Placed on a Table loaded from a CSV, a built-in scene compiles for
    /// the type it is bound to.
    #[test]
    fn keeping_the_first_rows_of_a_table_compiles() {
        let source = built_in_scenes()[0].source();
        let scene = CallableScene::from_source(SceneId::from_raw(1), "first rows", 0, source);
        let interface = scene.interface().unwrap().clone();
        let mut graph = DataGraph::new();
        let table = {
            let bundle = Bundle::table(
                vec![Member {
                    id: SlotId::new("x").unwrap(),
                    slot_type: SlotType::column_of(slots::TypeKind::Number),
                    role: None,
                }],
                vec![],
            )
            .unwrap();
            let path = graph.add_node(DtnConstant::new(PathValue::new("rows.csv")));
            let mut load = DtnLoadCsv::new(bundle).unwrap();
            load.path.connect(path);
            graph.add_node(load)
        };
        let bound_types = interface
            .bind(|_| table.data_type().as_slot().cloned())
            .unwrap();
        let (mut call, _) = scene
            .place("first rows", &bound_types, UpdateRate::EveryFrame)
            .unwrap();
        call.input_pin("table").unwrap().connect(table).unwrap();
        let count = graph.add_node(DtnConstant::new(IntegerValue(2)));
        call.input_pin("count").unwrap().connect(count).unwrap();
        let call = graph.add_node(call);
        graph.set_output(call.output_pin().unwrap());

        let tasks = Tasks::new(Config {
            cpu_workers: 1,
            blocking_workers: 0,
            worker_stack_size: None,
        })
        .unwrap();
        tasks
            .run_and_wait("build", move |task| async move {
                compiler::compile_root(Box::new(graph), &task).await
            })
            .unwrap();
        tasks.shutdown();
    }
}
