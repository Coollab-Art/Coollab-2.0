//! Scenes defined in Rust, each a DataNode of `compiler` built against what
//! its placement binds (the table operations - Keep the first rows, Sort,
//! Filter, Add columns - work on any Table; a scene with a function slot,
//! Filter's predicate, calls the scene picked for it): the
//! *built-in* format. Its source is a scene's id, which a project stores, and
//! [`built_in_scenes`] is every scene this build defines, which the library
//! lists. An id this build does not know - a project saved by a newer one -
//! is a scene that does not load, shown on the UiNodes placing it.
//!
//! The `test-support` feature adds the scenes tests place, here and in the
//! editor: a scene calling a function picked for it on each row of a Table,
//! and the functions to pick, a predicate among them.

use compiler::BoundSlots;
use compiler::data_graph::{DataGraph, DataNode, ErasedDataNode};
use compiler::table::{DtnAddColumns, DtnFilterRows, DtnKeepFirstRows, DtnSortRows};
use scene_format::SceneFormat;
use serde::{Deserialize, Serialize};
use slots::{Bundle, Interface, Role, SlotId, SlotType};
use std::path::Path;
use tasks::TaskContext;
use utils::{Error, Result, internal_error, user_error};

/// A built-in scene, by its id ([`BuiltInScene::id`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct BuiltInSource {
    pub id: String,
}

/// A scene this build defines in Rust: what the library lists it as, its
/// interface, and the DataNode it is for what a placement binds.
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
    /// the interface's order; each function picked for it, it calls.
    data_node: fn(&BoundSlots) -> Result<Box<dyn ErasedDataNode>>,
}

const KEEP_FIRST_ROWS: BuiltInScene = BuiltInScene {
    id: "table.keep_first_rows",
    label: "Keep the first rows",
    tab: "Table",
    category: "Rows",
    interface: DtnKeepFirstRows::interface,
    data_node: keep_first_rows,
};

const SORT: BuiltInScene = BuiltInScene {
    id: "table.sort",
    label: "Sort",
    tab: "Table",
    category: "Rows",
    interface: DtnSortRows::interface,
    data_node: |bound| Ok(Box::new(DtnSortRows::new(bound_table(bound, "table")?)?)),
};

const FILTER: BuiltInScene = BuiltInScene {
    id: "table.filter",
    label: "Filter",
    tab: "Table",
    category: "Rows",
    interface: DtnFilterRows::interface,
    data_node: |bound| {
        let predicate = bound.function(&SlotId::new("predicate")?)?;
        Ok(Box::new(DtnFilterRows::new(
            bound_table(bound, "table")?,
            predicate,
        )?))
    },
};

const ADD_COLUMNS: BuiltInScene = BuiltInScene {
    id: "table.add_columns",
    label: "Add columns",
    tab: "Table",
    category: "Columns",
    interface: DtnAddColumns::interface,
    data_node: |bound| {
        Ok(Box::new(DtnAddColumns::new(
            bound_table(bound, "table")?,
            bound_table(bound, "added")?,
        )?))
    },
};

#[cfg(not(any(test, feature = "test-support")))]
const BUILT_IN_SCENES: &[BuiltInScene] = &[KEEP_FIRST_ROWS, SORT, FILTER, ADD_COLUMNS];

#[cfg(any(test, feature = "test-support"))]
const BUILT_IN_SCENES: &[BuiltInScene] = &[
    KEEP_FIRST_ROWS,
    SORT,
    FILTER,
    ADD_COLUMNS,
    test_scenes::ON_EACH_ROW,
    test_scenes::DOUBLE_X,
    test_scenes::DOUBLE_Z,
    test_scenes::X_GREATER_THAN_Y,
];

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
        bound: &BoundSlots,
        _: &TaskContext,
    ) -> Result<(DataGraph, Vec<Error>)> {
        let scene = self.scene()?;
        let interface = scene.interface()?;
        let mut graph = DataGraph::new();
        let (parameters, _) = graph.declare_parameters(&interface.inputs, &bound.types)?;
        let mut node = (scene.data_node)(bound)?;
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
fn keep_first_rows(bound: &BoundSlots) -> Result<Box<dyn ErasedDataNode>> {
    Ok(Box::new(DtnKeepFirstRows::new(bound_table(
        bound, "table",
    )?)?))
}

/// The Table the generic input `input` is bound to.
fn bound_table(bound: &BoundSlots, input: &str) -> Result<Bundle> {
    match bound.types.type_of(&SlotId::new(input)?) {
        Some(SlotType::Bundle { bundle, .. }) => Ok(bundle.clone()),
        Some(SlotType::Simple(_)) | None => Err(internal_error!(
            "`{input}` is bound to no Table: {:?}",
            bound.types
        )),
    }
}

/// The scenes tests place: Call on each row, its function
/// picked among those reading a row's members and giving one number, and
/// two such functions - one fitting a Table of `x`, one not; and a
/// predicate, reading a row's `x` and `y`, for a Filter to pick.
#[cfg(any(test, feature = "test-support"))]
mod test_scenes {
    use super::{BuiltInScene, bound_table};
    use compiler::BoundSlots;
    use compiler::data_graph::ErasedDataNode;
    use compiler::ir::{DtnCompareNumbers, DtnMathExpression};
    use compiler::table::DtnCallOnEachRow;
    use runtime::operations::Comparison;
    use slots::{
        Accepts, BundleContract, Encoding, FloatWidth, FunctionConstraint, FunctionSlot, InputSlot,
        InputSlotContract, Interface, OutputSlot, OutputSlotContract, Produces, Shape, SimpleType,
        SlotId, TypeKind,
    };
    use utils::Result;

    pub const ON_EACH_ROW: BuiltInScene = BuiltInScene {
        id: "test.on_each_row",
        label: "Call on each row",
        tab: "Test",
        category: "Rows",
        interface: on_each_row_interface,
        data_node: on_each_row,
    };

    pub const DOUBLE_X: BuiltInScene = BuiltInScene {
        id: "test.double_x",
        label: "Double x",
        tab: "Test",
        category: "Functions",
        interface: || doubling_interface("x"),
        data_node: |_| Ok(Box::new(DtnMathExpression::new("{x} * 2.0"))),
    };

    pub const DOUBLE_Z: BuiltInScene = BuiltInScene {
        id: "test.double_z",
        label: "Double z",
        tab: "Test",
        category: "Functions",
        interface: || doubling_interface("z"),
        data_node: |_| Ok(Box::new(DtnMathExpression::new("{z} * 2.0"))),
    };

    pub const X_GREATER_THAN_Y: BuiltInScene = BuiltInScene {
        id: "test.x_greater_than_y",
        label: "x greater than y",
        tab: "Test",
        category: "Functions",
        interface: x_greater_than_y_interface,
        data_node: |_| Ok(Box::new(DtnCompareNumbers::new(Comparison::Greater))),
    };

    fn number() -> SimpleType {
        SimpleType::single(TypeKind::Number)
    }

    /// Any Table, a function giving a number called on each of its rows, and
    /// the numbers it gave out, a column.
    fn on_each_row_interface() -> Result<Interface> {
        let table = InputSlotContract::bundle(
            SlotId::new("table")?,
            BundleContract::new(Vec::new(), true)?,
        )
        .generic();
        let values = OutputSlotContract::new(
            SlotId::new("values")?,
            number().in_shape(Shape::Buffer),
            Produces::Fixed(Encoding::Number(FloatWidth::F64)),
        );
        let function = FunctionSlot::new(
            SlotId::new("function")?,
            FunctionConstraint::OnRow {
                table: table.id.clone(),
                gives: vec![number()],
            },
        );
        Ok(Interface {
            inputs: vec![InputSlot::new(table)],
            outputs: vec![OutputSlot::new(values)],
            functions: vec![function],
        })
    }

    fn on_each_row(bound: &BoundSlots) -> Result<Box<dyn ErasedDataNode>> {
        let function = bound.function(&SlotId::new("function")?)?;
        Ok(Box::new(DtnCallOnEachRow::new(
            bound_table(bound, "table")?,
            function,
        )?))
    }

    /// The numbers `x` and `y` in, whether `x` is the greater out.
    fn x_greater_than_y_interface() -> Result<Interface> {
        let number = |id: &str| -> Result<InputSlot> {
            Ok(InputSlot::new(InputSlotContract::new(
                SlotId::new(id)?,
                number(),
                Accepts::only(Encoding::Number(FloatWidth::F64)),
            )))
        };
        Ok(Interface {
            inputs: vec![number("x")?, number("y")?],
            outputs: vec![OutputSlot::new(OutputSlotContract::new(
                SlotId::new("passes")?,
                SimpleType::single(TypeKind::Bool),
                Produces::AtRuntime,
            ))],
            functions: Vec::new(),
        })
    }

    /// The number `input` in, twice it out.
    fn doubling_interface(input: &str) -> Result<Interface> {
        Ok(Interface {
            inputs: vec![InputSlot::new(InputSlotContract::new(
                SlotId::new(input)?,
                number(),
                Accepts::only(Encoding::Number(FloatWidth::F64)),
            ))],
            outputs: vec![OutputSlot::new(OutputSlotContract::new(
                SlotId::new("twice")?,
                number(),
                Produces::AtRuntime,
            ))],
            functions: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use compiler::ir::{DtnConstant, DtnConstantDyn};
    use compiler::table::DtnLoadCsv;
    use runtime::operations::UpdateRate;
    use scene_format::{CallableScene, SceneId};
    use slots::prelude::{BoolValue, IntegerValue, PathValue, TextValue, Value};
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

    /// Placed on a Table loaded from a CSV, a built-in table operation
    /// compiles for the type it is bound to.
    #[test]
    fn the_table_operations_compile_placed_on_a_table() {
        compiles_placed_on_a_table(
            "table.keep_first_rows",
            vec![("count", Value::Integer(IntegerValue(2)))],
        );
        compiles_placed_on_a_table(
            "table.sort",
            vec![
                ("key", Value::Text(TextValue("x".to_owned()))),
                ("descending", Value::Bool(BoolValue(true))),
            ],
        );
        compiles_placed_on_a_table("table.add_columns", Vec::new());
    }

    /// Places the built-in scene `id`, each generic input wired a Table of
    /// a column `x` loaded from a CSV, and each of `values` into its input,
    /// and compiles it.
    fn compiles_placed_on_a_table(id: &str, values: Vec<(&str, Value)>) {
        let source = built_in_scenes()
            .iter()
            .find(|scene| scene.id == id)
            .unwrap()
            .source();
        let scene = CallableScene::from_source(SceneId::from_raw(1), id, 0, source);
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
        let bound = BoundSlots::of_types(
            interface
                .bind(|_| table.data_type().as_slot().cloned())
                .unwrap(),
        );
        let (mut call, _) = scene.place(id, &bound, UpdateRate::EveryFrame).unwrap();
        for input in interface
            .inputs
            .iter()
            .filter(|input| input.contract.generic)
        {
            call.input_pin(input.contract.id.as_str())
                .unwrap()
                .connect(table.clone())
                .unwrap();
        }
        for (input, value) in values {
            let value = graph.add_node(DtnConstantDyn::new(value));
            call.input_pin(input).unwrap().connect(value).unwrap();
        }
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
