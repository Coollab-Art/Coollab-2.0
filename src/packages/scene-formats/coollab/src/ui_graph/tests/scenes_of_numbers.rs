use super::*;
use crate::BuiltInSource;
use compiler::hir_graph::HirGraph;
use compiler::ir::{HirConstant, HirParameterDyn};
use compiler::pin::InputPinGroup;
use compiler::table::HirLoadCsv;
use runtime::operations::prelude::DataType;
use runtime::operations::prelude::{DataFunction, OpIndex, Operand, Operation};
use runtime::operations::{OpCall, OpConvert, OpForEachRow, RowArgument};
use scene_format::SceneFormat;
use slots::prelude::{IntegerValue, NumberValue, PathValue};
use slots::{
    AcceptedEncodings, BundleContract, EditingSpec, Encoding, Fit, InputSlot, InputSlotContract,
    Interface, LeafType, OutputSlot, OutputSlotContract, PercentageToNumber, ProducedEncoding,
    ResolvedFit, SlotId, ValueRange, ValueType, ValueTypeStep, WireReading,
};
use tasks::TaskContext;

/// A scene of numbers, by what it does.
#[derive(Debug, Clone, Hash, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum NumberScene {
    /// Outputs `pair`: the number `a`, 1, and the integer `b`, 2.
    Pair,
    /// Outputs the number `n`, 5.
    Five,
    /// Outputs its number input `x` as `out`.
    TakesNumber,
    /// Outputs its input `pair`, a number `a` and an integer `b`, as
    /// `pair`.
    TakesPair,
    /// Takes `nested`: a `pair` as `TakesPair` takes it, and a number
    /// `c`, which it outputs as `out`.
    TakesNested,
    /// Outputs `rows`, a Table of a number column `x` and an integer
    /// column `n`, loaded from a CSV.
    Rows,
    /// Outputs its number input `x` as `out`, and takes a number
    /// `factor` it reads nothing of.
    TakesNumberAndFactor,
    /// Outputs its input `level`, a Percentage, as `out`.
    TakesLevel,
    /// Outputs its number input `x`, its control showing 2 to 10, as `out`.
    TakesRangedNumber,
}

const PAIR_ID: SceneId = SceneId::from_raw(10);
const FIVE_ID: SceneId = SceneId::from_raw(11);
const TAKES_NUMBER_ID: SceneId = SceneId::from_raw(12);
const TAKES_PAIR_ID: SceneId = SceneId::from_raw(13);
const TAKES_NESTED_ID: SceneId = SceneId::from_raw(14);
const ROWS_ID: SceneId = SceneId::from_raw(15);
const FIRST_ROWS_ID: SceneId = SceneId::from_raw(16);
const TAKES_NUMBER_AND_FACTOR_ID: SceneId = SceneId::from_raw(17);
const ON_EACH_ROW_ID: SceneId = SceneId::from_raw(18);
const DOUBLE_X_ID: SceneId = SceneId::from_raw(19);
const DOUBLE_Z_ID: SceneId = SceneId::from_raw(20);
const TAKES_LEVEL_ID: SceneId = SceneId::from_raw(21);
const TAKES_RANGED_NUMBER_ID: SceneId = SceneId::from_raw(22);

impl SceneFormat for NumberScene {
    fn interface(&self) -> Result<(Interface, Vec<Error>)> {
        let interface = match self {
            NumberScene::Pair => Interface {
                inputs: Vec::new(),
                outputs: vec![pair_output()],
            },
            NumberScene::Five => Interface {
                inputs: Vec::new(),
                outputs: vec![OutputSlot::new(number_output("n"))],
            },
            NumberScene::TakesNumber => Interface {
                inputs: vec![InputSlot::new(number_input("x"))],
                outputs: vec![OutputSlot::new(number_output("out"))],
            },
            NumberScene::TakesRangedNumber => Interface {
                inputs: vec![
                    InputSlot::new(number_input("x"))
                        .with_editing_spec(EditingSpec::of_soft_range(2.0, 10.0)),
                ],
                outputs: vec![OutputSlot::new(number_output("out"))],
            },
            NumberScene::TakesNumberAndFactor => Interface {
                inputs: vec![
                    InputSlot::new(number_input("x")),
                    InputSlot::new(number_input("factor")),
                ],
                outputs: vec![OutputSlot::new(number_output("out"))],
            },
            NumberScene::TakesLevel => Interface {
                inputs: vec![InputSlot::new(InputSlotContract::new(
                    id("level"),
                    LeafType::single(ValueType::Percentage),
                    AcceptedEncodings::only(Encoding::Percentage),
                ))],
                outputs: vec![OutputSlot::new(OutputSlotContract::new(
                    id("out"),
                    LeafType::single(ValueType::Percentage),
                    ProducedEncoding::AtRuntime,
                ))],
            },
            NumberScene::TakesPair => Interface {
                inputs: vec![InputSlot::new(pair_input())],
                outputs: vec![pair_output()],
            },
            NumberScene::TakesNested => Interface {
                inputs: vec![InputSlot::new(InputSlotContract::bundle(
                    id("nested"),
                    BundleContract::new(vec![pair_input(), number_input("c")], false).unwrap(),
                ))],
                outputs: vec![OutputSlot::new(number_output("out"))],
            },
            NumberScene::Rows => Interface {
                inputs: Vec::new(),
                outputs: vec![OutputSlot::new(OutputSlotContract::bundle(
                    id("rows"),
                    BundleContract::new(
                        vec![
                            column_output("x", ValueType::Number),
                            column_output("n", ValueType::Integer),
                        ],
                        true,
                    )
                    .unwrap(),
                ))],
            },
        };
        Ok((interface, Vec::new()))
    }

    async fn build_graph(
        &self,
        _: &str,
        _: &BoundSlots,
        _: &TaskContext,
    ) -> Result<(HirGraph, Vec<Error>)> {
        let mut graph = HirGraph::new();
        match self {
            NumberScene::Pair => {
                let mut pair = HirBundle::new(pair_bundle());
                let a = graph.add_node(HirConstant::new(NumberValue(1.0)));
                pair.input_pin("a")?.connect(a)?;
                let b = graph.add_node(HirConstant::new(IntegerValue(2)));
                pair.input_pin("b")?.connect(b)?;
                let pair = graph.add_node(pair);
                graph.add_output("pair", pair);
            }
            NumberScene::Five => {
                let five = graph.add_node(HirConstant::new(NumberValue(5.0)));
                graph.add_output("n", five);
            }
            NumberScene::TakesNumber
            | NumberScene::TakesRangedNumber
            | NumberScene::TakesNumberAndFactor => {
                let x = graph.add_node(HirParameterDyn::new(0, DataType::NUMBER));
                graph.add_output("out", x);
            }
            NumberScene::TakesLevel => {
                let level = graph.add_node(HirParameterDyn::new(0, DataType::PERCENTAGE));
                graph.add_output("out", level);
            }
            NumberScene::TakesPair => {
                let pair = graph.add_node(HirParameterDyn::new(
                    0,
                    DataType::Slot(SlotType::bundle(pair_bundle())),
                ));
                graph.add_output("pair", pair);
            }
            NumberScene::TakesNested => {
                let (interface, _) = self.interface()?;
                let nested = interface.inputs[0].contract.slot_type();
                let SlotType::Bundle { bundle, .. } = nested.clone() else {
                    unreachable!("a Bundle contract is a Bundle");
                };
                let nested = graph.add_node(HirParameterDyn::new(0, DataType::Slot(nested)));
                let c = {
                    let mut c = HirBundleMember::new(bundle, &id("c"))?;
                    c.bundle.connect(nested)?;
                    graph.add_node(c)
                };
                graph.add_output("out", c);
            }
            NumberScene::Rows => {
                let (interface, _) = self.interface()?;
                let table = interface.outputs[0]
                    .contract
                    .slot_type()
                    .as_table()
                    .expect("the rows are a Table");
                let path = graph.add_node(HirConstant::new(PathValue::new("rows.csv")));
                let mut rows = HirLoadCsv::new(table)?;
                rows.path.connect(path);
                let rows = graph.add_node(rows);
                graph.add_output("rows", rows);
            }
        }
        Ok((graph, Vec::new()))
    }
}

fn id(text: &str) -> SlotId {
    SlotId::new(text).unwrap()
}

fn number_input(slot: &str) -> InputSlotContract {
    InputSlotContract::new(
        id(slot),
        LeafType::single(ValueType::Number),
        AcceptedEncodings::only(Encoding::Number),
    )
}

/// The input `pair`: a number `a` and an integer `b`.
fn pair_input() -> InputSlotContract {
    let integer = InputSlotContract::new(
        id("b"),
        LeafType::single(ValueType::Integer),
        AcceptedEncodings::only(Encoding::Integer),
    );
    InputSlotContract::bundle(
        id("pair"),
        BundleContract::new(vec![number_input("a"), integer], false).unwrap(),
    )
}

fn number_output(slot: &str) -> OutputSlotContract {
    OutputSlotContract::new(
        id(slot),
        LeafType::single(ValueType::Number),
        ProducedEncoding::AtRuntime,
    )
}

fn column_output(slot: &str, value_type: ValueType) -> OutputSlotContract {
    OutputSlotContract::new(
        id(slot),
        LeafType::list(value_type),
        ProducedEncoding::AtRuntime,
    )
}

fn pair_output() -> OutputSlot {
    let integer = OutputSlotContract::new(
        id("b"),
        LeafType::single(ValueType::Integer),
        ProducedEncoding::AtRuntime,
    );
    OutputSlot::new(OutputSlotContract::bundle(
        id("pair"),
        BundleContract::new(vec![number_output("a"), integer], false).unwrap(),
    ))
}

fn pair_bundle() -> Bundle {
    let SlotType::Bundle { bundle, .. } = pair_output().contract.slot_type() else {
        unreachable!("a Bundle contract is a Bundle");
    };
    bundle
}

fn number_scenes() -> Scenes {
    let mut scenes = Scenes::new();
    for (id, name, scene) in [
        (PAIR_ID, "pair", NumberScene::Pair),
        (FIVE_ID, "five", NumberScene::Five),
        (TAKES_NUMBER_ID, "takes number", NumberScene::TakesNumber),
        (TAKES_PAIR_ID, "takes pair", NumberScene::TakesPair),
        (TAKES_NESTED_ID, "takes nested", NumberScene::TakesNested),
        (ROWS_ID, "rows", NumberScene::Rows),
        (
            TAKES_NUMBER_AND_FACTOR_ID,
            "takes number and factor",
            NumberScene::TakesNumberAndFactor,
        ),
        (TAKES_LEVEL_ID, "takes level", NumberScene::TakesLevel),
        (
            TAKES_RANGED_NUMBER_ID,
            "takes ranged number",
            NumberScene::TakesRangedNumber,
        ),
    ] {
        scenes.insert_keeping_compiles(Scene::from_source(
            id,
            name,
            SceneHashes::of_whole_source(0),
            scene,
        ));
    }
    // Takes any Table, generic, and outputs its first rows: the
    // same Table.
    let first_rows = BuiltInSource {
        id: "table.keep_first_rows".to_owned(),
    };
    scenes.insert_keeping_compiles(Scene::from_source(
        FIRST_ROWS_ID,
        "first rows",
        SceneHashes::of_whole_source(0),
        first_rows,
    ));
    // Calls a function picked for it, giving a number, on each row
    // of any Table; and two such functions, of the number `x` and
    // of the number `z`.
    for (id, name, built_in) in [
        (ON_EACH_ROW_ID, "on each row", "test.on_each_row"),
        (DOUBLE_X_ID, "double x", "test.double_x"),
        (DOUBLE_Z_ID, "double z", "test.double_z"),
    ] {
        let source = BuiltInSource {
            id: built_in.to_owned(),
        };
        scenes.insert_keeping_compiles(Scene::from_source(
            id,
            name,
            SceneHashes::of_whole_source(0),
            source,
        ));
    }
    scenes
}

/// Rows of a number `x` and an integer `n` into Call on each row,
/// `picked` for its function.
fn rows_on_each_row(picked: Option<SceneId>) -> Previewed {
    let on_each_row = ui_node(ON_EACH_ROW_ID, "on each row");
    let mut nodes = vec![ui_node(ROWS_ID, "rows")];
    let mut connections = vec![connection(0, "rows", 1, "table")];
    if let Some(picked) = picked {
        nodes.push(owned_by(&on_each_row, "function", picked, "picked"));
        connections.push(connection(2, "main", 1, "function"));
    }
    nodes.insert(1, on_each_row);
    Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes,
            connections,
        },
        shown: UiNodeIndex(1),
    }
}

/// The scene picked for a function input is called: it compiles with
/// the graph, whichever fitting scene is picked.
#[test]
fn the_scene_picked_for_a_function_slot_is_called() {
    for picked in [DOUBLE_X_ID, TAKES_NUMBER_ID] {
        let scenes = number_scenes();
        compile_against(&rows_on_each_row(Some(picked)), &scenes).unwrap();
        let callee = scenes
            .get(picked)
            .unwrap()
            .callee_for(&BoundSlots::default());
        assert!(callee.compiled().is_ok(), "{picked}");
    }
}

/// No scene picked, one gone, or one that does not fit the slot is
/// the user's to fix, on the UiNode.
#[test]
fn a_missing_gone_or_misfit_pick_is_an_error_on_its_ui_node() {
    for picked in [None, Some(MISSING_ID), Some(DOUBLE_Z_ID), Some(PAIR_ID)] {
        let previewed = rows_on_each_row(picked);
        let error = build_preview(&previewed, &number_scenes()).unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::User, "{picked:?}");
        assert_eq!(
            error.find::<NodeId>(),
            Some(&previewed.graph.nodes[1].id),
            "{picked:?}"
        );
    }
}

/// Each call of an entry function, by the label of the UiNode placing it.
type CallsByLabel = BTreeMap<String, (OpIndex, OpCall)>;

/// `graph` compiled: its entry function, and each call in it, by
/// the label of the UiNode placing it.
fn calls(previewed: &Previewed) -> Result<(Arc<DataFunction>, CallsByLabel)> {
    calls_against(previewed, &number_scenes())
}

fn calls_against(
    previewed: &Previewed,
    scenes: &Scenes,
) -> Result<(Arc<DataFunction>, CallsByLabel)> {
    let executable = compile_against(previewed, scenes)?;
    let function = executable.entry_function().clone();
    let calls = function
        .code
        .operations
        .iter()
        .enumerate()
        .filter_map(|(index, operation)| match operation {
            Operation::Call(call) => Some((
                function.label(OpIndex(index))?.to_owned(),
                (OpIndex(index), call.clone()),
            )),
            _ => None,
        })
        .collect();
    Ok((function, calls))
}

/// What each argument of `call` reads.
fn arguments(call: &OpCall) -> Vec<Operand> {
    call.arguments
        .iter()
        .map(|argument| argument.from)
        .collect()
}

fn output_of(call: OpIndex, output: usize) -> Operand {
    Operand::Op { op: call, output }
}

/// A generic input is bound to the type wired into it, which an
/// output the same as it gives on: through two UiNodes keeping the
/// first rows, the Table comes out of the type it went in.
#[test]
fn a_generic_input_is_bound_through_a_chain_of_ui_nodes() {
    let previewed = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![
                ui_node(ROWS_ID, "rows"),
                ui_node(FIRST_ROWS_ID, "first"),
                ui_node(FIRST_ROWS_ID, "second"),
            ],
            connections: vec![
                connection(0, "rows", 1, "table"),
                connection(1, "kept", 2, "table"),
            ],
        },
        shown: UiNodeIndex(2),
    };
    let scenes = number_scenes();
    let (graph, _) = build_preview(&previewed, &scenes).unwrap();
    let rows_type = scenes.interface(ROWS_ID).unwrap().outputs[0]
        .contract
        .slot_type();
    let [output] = &graph.output_pin_specs()[..] else {
        panic!("the graph has one output");
    };
    assert_eq!(output.pin_type, DataType::Slot(rows_type).into());
    compile_against(&previewed, &scenes).unwrap();
}

/// The calls per row of a compiled graph's entry function, in order.
fn per_row_ops(previewed: &Previewed) -> Result<Vec<OpForEachRow>> {
    let executable = compile_against(previewed, &number_scenes())?;
    Ok(executable
        .entry_function()
        .code
        .operations
        .iter()
        .filter_map(|operation| match operation {
            Operation::ForEachRow(op) => Some(op.clone()),
            _ => None,
        })
        .collect())
}

/// A Table wired into an input taking one number applies the UiNode
/// to every row, the input reading the column of its id; its output
/// is a column, one number per row.
#[test]
fn a_table_into_an_input_of_one_value_applies_the_ui_node_to_every_row() {
    let previewed = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![
                ui_node(ROWS_ID, "rows"),
                ui_node(TAKES_NUMBER_ID, "takes number"),
            ],
            connections: vec![connection(0, "rows", 1, "x")],
        },
        shown: UiNodeIndex(1),
    };
    let (graph, _) = build_preview(&previewed, &number_scenes()).unwrap();
    let [output] = &graph.output_pin_specs()[..] else {
        panic!("the graph has one output");
    };
    assert_eq!(output.pin_type, DataType::NUMBER_BUFFER.into());
    let [per_row] = &per_row_ops(&previewed).unwrap()[..] else {
        panic!("one UiNode is applied to every row");
    };
    assert!(matches!(per_row.arguments[..], [RowArgument::Row { .. }]));
    assert_eq!(
        per_row.call_site,
        Some(UiNodePath::of_ui_node(previewed.graph.nodes[1].id))
    );
}

/// The input wired one value gives it to every row.
#[test]
fn an_input_wired_one_value_is_shared_by_every_row() {
    let previewed = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![
                ui_node(ROWS_ID, "rows"),
                ui_node(FIVE_ID, "five"),
                ui_node(TAKES_NUMBER_AND_FACTOR_ID, "takes number and factor"),
            ],
            connections: vec![
                connection(0, "rows", 2, "x"),
                connection(1, "n", 2, "factor"),
            ],
        },
        shown: UiNodeIndex(2),
    };
    let [per_row] = &per_row_ops(&previewed).unwrap()[..] else {
        panic!("one UiNode is applied to every row");
    };
    assert!(matches!(
        per_row.arguments[..],
        [RowArgument::Row { .. }, RowArgument::Shared(_)]
    ));
}

/// An input left unwired on a UiNode applied to every row reads the
/// entry its pin sets, keyed as when it is not applied per row.
#[test]
fn an_unwired_input_of_a_ui_node_applied_per_row_reads_its_pins_entry() {
    let previewed = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![
                ui_node(ROWS_ID, "rows"),
                ui_node(TAKES_NUMBER_AND_FACTOR_ID, "takes"),
            ],
            connections: vec![connection(0, "rows", 1, "x")],
        },
        shown: UiNodeIndex(1),
    };
    let executable = compile_against(&previewed, &number_scenes()).unwrap();
    let factor = ValueKey::UnwiredNodeInput {
        scene: GRAPH_ID,
        node: previewed.graph.nodes[1].id,
        slot: path("factor"),
    };
    assert!(
        executable
            .stored_reads()
            .unwrap()
            .iter()
            .any(|read| read.key == factor)
    );
}

/// A UiNode applied to every row gives a column, which applies the
/// next UiNode taking one value to every row in turn.
#[test]
fn a_column_out_of_one_ui_node_applied_per_row_feeds_the_next_per_row() {
    let previewed = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![
                ui_node(ROWS_ID, "rows"),
                ui_node(TAKES_NUMBER_ID, "first"),
                ui_node(TAKES_NUMBER_AND_FACTOR_ID, "second"),
            ],
            connections: vec![connection(0, "rows", 1, "x"), connection(1, "out", 2, "x")],
        },
        shown: UiNodeIndex(2),
    };
    assert_eq!(per_row_ops(&previewed).unwrap().len(), 2);
}

/// A Table with no column for the input is the user's to fix: by
/// name, or a role; a column of integers does not feed a number.
#[test]
fn a_table_with_no_column_for_the_input_is_an_error() {
    for input in ["factor", "x"] {
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![
                    ui_node(ROWS_ID, "rows"),
                    ui_node(FIRST_ROWS_ID, "first"),
                    ui_node(TAKES_NUMBER_AND_FACTOR_ID, "takes"),
                ],
                connections: vec![
                    connection(0, "rows", 1, "table"),
                    connection(1, "kept.n", 2, input),
                ],
            },
            shown: UiNodeIndex(2),
        };
        let error = build_preview(&previewed, &number_scenes()).unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::User, "{input}");
    }
    let previewed = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![
                ui_node(ROWS_ID, "rows"),
                ui_node(TAKES_NUMBER_AND_FACTOR_ID, "takes"),
            ],
            connections: vec![connection(0, "rows", 1, "factor")],
        },
        shown: UiNodeIndex(1),
    };
    let error = build_preview(&previewed, &number_scenes()).unwrap_err();
    assert_eq!(error.kind(), utils::ErrorKind::User);
}

/// A generic input wired nothing has no type to be bound to.
#[test]
fn a_generic_input_wired_nothing_is_an_error() {
    let previewed = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![ui_node(FIRST_ROWS_ID, "first")],
            connections: vec![],
        },
        shown: UiNodeIndex(0),
    };
    assert!(build_preview(&previewed, &number_scenes()).is_err());
}

/// A wire from the member `a` of a split output reads that member's
/// output of the call alone.
#[test]
fn a_wire_from_an_output_member_reads_that_member_alone() {
    let previewed = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![
                ui_node(PAIR_ID, "pair"),
                ui_node(TAKES_NUMBER_ID, "takes number"),
            ],
            connections: vec![connection(0, "pair.a", 1, "x")],
        },
        shown: UiNodeIndex(1),
    };
    let (_, calls) = calls(&previewed).unwrap();
    let (pair, _) = calls["pair"];
    assert_eq!(arguments(&calls["takes number"].1), [output_of(pair, 0)]);
}

/// The conversion op feeding the argument of the call `label`.
fn conversion_into(previewed: &Previewed, label: &str) -> OpConvert {
    conversion_into_against(previewed, label, &number_scenes())
}

fn conversion_into_against(previewed: &Previewed, label: &str, scenes: &Scenes) -> OpConvert {
    let (function, calls) = calls_against(previewed, scenes).unwrap();
    let Operand::Op { op, .. } = arguments(&calls[label].1)[0] else {
        panic!("the argument is an op's output");
    };
    match &function.code.operations[op.0] {
        Operation::Convert(convert) => convert.clone(),
        other => panic!("the argument is converted, not {other:?}"),
    }
}

/// An integer is a subtype of a number: it plugs without asking, and
/// the compiled graph widens it explicitly.
#[test]
fn an_integer_wired_into_a_number_input_is_widened() {
    let previewed = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![
                ui_node(PAIR_ID, "pair"),
                ui_node(TAKES_NUMBER_ID, "takes number"),
            ],
            connections: vec![connection(0, "pair.b", 1, "x")],
        },
        shown: UiNodeIndex(1),
    };
    let widened = conversion_into(&previewed, "takes number");
    assert_eq!(
        widened.conversion.value.value_type_step,
        Some(ValueTypeStep::Subtype)
    );
    assert_eq!(widened.to, DataType::NUMBER);
}

fn number_into_level(conversion: Option<Conversion>) -> Previewed {
    let mut wire = connection(0, "n", 1, "level");
    wire.conversion = conversion;
    Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![
                ui_node(FIVE_ID, "five"),
                ui_node(TAKES_LEVEL_ID, "takes level"),
            ],
            connections: vec![wire],
        },
        shown: UiNodeIndex(1),
    }
}

/// A number into a Percentage can leave [0, 1]: read as one, kept as is by default - 1.2 is
/// 120% of its range - wrapped when the wire says so.
#[test]
fn a_wire_s_choice_is_the_conversion_inserted() {
    let as_is = conversion_into(&number_into_level(None), "takes level");
    assert_eq!(
        as_is.conversion.value.value_type_step,
        Some(ValueTypeStep::Relabel)
    );
    assert_eq!(as_is.conversion.value.fit, None);
    let wrap = Conversion {
        fit: Some(Fit::Wrap),
        ..Conversion::default()
    };
    let wrapped = conversion_into(&number_into_level(Some(wrap)), "takes level");
    assert!(matches!(
        wrapped.conversion.value.fit,
        Some(ResolvedFit::Wrap { .. })
    ));
}

/// A choice stored for other types - the wire once came from a
/// Percentage - is no longer offered: the default replaces it, with a
/// warning.
#[test]
fn a_stale_choice_falls_back_to_the_default_with_a_warning() {
    let remap = Conversion {
        wire_reading: Some(WireReading::PercentageToNumber(PercentageToNumber::AsIs)),
        ..Conversion::default()
    };
    let previewed = number_into_level(Some(remap));
    let (_, warnings) = compile_with_warnings(&previewed, &number_scenes()).unwrap();
    assert_eq!(warnings.len(), 1);
    let as_is = conversion_into(&previewed, "takes level");
    assert_eq!(
        as_is.conversion.value.value_type_step,
        Some(ValueTypeStep::Relabel)
    );
}

/// A percentage of a range wired into a number is remapped onto the range stored on its wire,
/// which connecting it copied there, never onto the range the input's control shows: kept as is
/// where the wire stores nothing.
#[test]
fn a_percentage_into_a_number_is_remapped_onto_the_range_its_wire_stores() {
    let level_into_ranged_number = |conversion| {
        let mut wire = connection(0, "out", 1, "x");
        wire.conversion = conversion;
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![
                    ui_node(TAKES_LEVEL_ID, "takes level"),
                    ui_node(TAKES_RANGED_NUMBER_ID, "takes ranged number"),
                ],
                connections: vec![wire],
            },
            shown: UiNodeIndex(1),
        };
        conversion_into(&previewed, "takes ranged number")
            .conversion
            .value
    };
    let as_is = level_into_ranged_number(None);
    assert_eq!(
        as_is.value_type_step,
        Some(ValueTypeStep::Relabel),
        "the input's soft range is not followed"
    );
    let onto_one_to_three = Conversion {
        wire_reading: Some(WireReading::PercentageToNumber(PercentageToNumber::Remap(
            ValueRange::new(1.0, 3.0),
        ))),
        ..Conversion::default()
    };
    let Some(ValueTypeStep::Remap(remap)) =
        level_into_ranged_number(Some(onto_one_to_three)).value_type_step
    else {
        panic!("a percentage remapped onto a range");
    };
    assert_eq!(remap.applied(0.5), 2.0);
}

/// An image into a number is no conversion but an operation: refused,
/// naming the UiNodes that would bridge it.
#[test]
fn a_refused_wire_errs_with_its_quick_fixes() {
    let mut scenes = number_scenes();
    let generator =
        IsfSource::read_beside(Path::new("nowhere"), "generator.fs", GENERATOR).unwrap();
    scenes.insert_keeping_compiles(Scene::from_source(
        GENERATOR_ID,
        "generator.fs",
        SceneHashes::of_whole_source(0),
        generator,
    ));
    let previewed = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![
                ui_node(GENERATOR_ID, "generator"),
                ui_node(TAKES_NUMBER_ID, "takes number"),
            ],
            connections: vec![wire(0, 1, "x")],
        },
        shown: UiNodeIndex(1),
    };
    let Err(error) = build_preview(&previewed, &scenes) else {
        panic!("an image does not plug into a number");
    };
    assert_eq!(error.kind(), utils::ErrorKind::User);
}

/// Each member of a split input takes the wire into it, from two
/// producers.
#[test]
fn a_split_input_is_composed_from_the_wires_into_its_members() {
    let mut takes_pair = ui_node(TAKES_PAIR_ID, "takes pair");
    takes_pair.split_inputs.insert(path("pair"));
    let previewed = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![
                ui_node(FIVE_ID, "five"),
                ui_node(PAIR_ID, "pair"),
                takes_pair,
            ],
            connections: vec![
                connection(0, "n", 2, "pair.a"),
                connection(1, "pair.b", 2, "pair.b"),
            ],
        },
        shown: UiNodeIndex(2),
    };
    let (_, calls) = calls(&previewed).unwrap();
    let (five, _) = calls["five"];
    let (pair, _) = calls["pair"];
    assert_eq!(
        arguments(&calls["takes pair"].1),
        [output_of(five, 0), output_of(pair, 1)]
    );
}

/// The rest supplies the members left unwired; the one wired
/// overrides the rest's.
#[test]
fn the_rest_supplies_the_members_left_unwired() {
    let mut takes_pair = ui_node(TAKES_PAIR_ID, "takes pair");
    takes_pair.split_inputs.insert(path("pair"));
    let previewed = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![
                ui_node(FIVE_ID, "five"),
                ui_node(PAIR_ID, "pair"),
                takes_pair,
            ],
            connections: vec![
                connection(0, "n", 2, "pair.a"),
                connection(1, "pair", 2, "pair"),
            ],
        },
        shown: UiNodeIndex(2),
    };
    let (_, calls) = calls(&previewed).unwrap();
    let (five, _) = calls["five"];
    let (pair, _) = calls["pair"];
    assert_eq!(
        arguments(&calls["takes pair"].1),
        [output_of(five, 0), output_of(pair, 1)]
    );
}

/// A split input with nothing wired plugs each value member with an
/// entry of its own.
#[test]
fn an_unwired_value_member_is_plugged_with_an_entry_of_its_own() {
    let mut takes_pair = ui_node(TAKES_PAIR_ID, "takes pair");
    takes_pair.split_inputs.insert(path("pair"));
    let previewed = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![takes_pair],
            connections: Vec::new(),
        },
        shown: UiNodeIndex(0),
    };
    let (function, calls) = calls(&previewed).unwrap();
    let arguments = arguments(&calls["takes pair"].1);
    assert!(
        arguments
            .iter()
            .all(|argument| matches!(argument, Operand::Stored(_)))
    );
    let slots: Vec<String> = function
        .code
        .stored_reads
        .iter()
        .filter_map(|read| match &read.key {
            ValueKey::UnwiredNodeInput { slot, .. } => Some(slot.to_string()),
            ValueKey::Shared(_) | ValueKey::BuiltIn(_) => None,
        })
        .collect();
    assert_eq!(slots, ["pair.a", "pair.b"]);
}

/// A wire into a member of an input composes it, split or not: the
/// member left unwired is plugged.
#[test]
fn a_wire_into_a_member_composes_its_input() {
    let previewed = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![
                ui_node(FIVE_ID, "five"),
                ui_node(TAKES_PAIR_ID, "takes pair"),
            ],
            connections: vec![connection(0, "n", 1, "pair.a")],
        },
        shown: UiNodeIndex(1),
    };
    let (_, calls) = calls(&previewed).unwrap();
    let (five, _) = calls["five"];
    assert_eq!(arguments(&calls["takes pair"].1)[0], output_of(five, 0));
}

/// A member split again is composed alike, at any depth: its own
/// rest supplies its members left unwired.
#[test]
fn a_member_split_again_is_composed_from_its_own_members() {
    let mut takes_nested = ui_node(TAKES_NESTED_ID, "takes nested");
    takes_nested.split_inputs.insert(path("nested"));
    takes_nested.split_inputs.insert(path("nested.pair"));
    let previewed = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![
                ui_node(FIVE_ID, "five"),
                ui_node(PAIR_ID, "pair"),
                takes_nested,
            ],
            connections: vec![
                connection(0, "n", 2, "nested.pair.a"),
                connection(1, "pair", 2, "nested.pair"),
                connection(0, "n", 2, "nested.c"),
            ],
        },
        shown: UiNodeIndex(2),
    };
    let (_, calls) = calls(&previewed).unwrap();
    let (five, _) = calls["five"];
    let (pair, _) = calls["pair"];
    assert_eq!(
        arguments(&calls["takes nested"].1),
        [output_of(five, 0), output_of(pair, 1), output_of(five, 0)]
    );
}

/// A split kept from before the scene lost the input, or made it
/// a leaf, splits nothing: the UiNode still compiles.
#[test]
fn a_split_of_an_input_the_scene_no_longer_has_is_ignored() {
    let mut takes_number = ui_node(TAKES_NUMBER_ID, "takes number");
    takes_number.split_inputs.insert(path("gone"));
    takes_number.split_inputs.insert(path("x"));
    let previewed = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![takes_number],
            connections: Vec::new(),
        },
        shown: UiNodeIndex(0),
    };
    calls(&previewed).unwrap();
}

/// A wire into a member the input does not have is the user's to
/// fix, as one into an input the UiNode does not have is.
#[test]
fn a_wire_into_a_missing_member_is_an_error() {
    let previewed = Previewed {
        graph: UiGraph {
            scene: GRAPH_ID,
            nodes: vec![
                ui_node(FIVE_ID, "five"),
                ui_node(TAKES_PAIR_ID, "takes pair"),
            ],
            connections: vec![connection(0, "n", 1, "pair.c")],
        },
        shown: UiNodeIndex(1),
    };
    assert!(calls(&previewed).is_err());
}

/// Graphs as scenes: their Input and Output UiNodes are their
/// interface, and a graph places another.
mod graph_scenes {
    use super::*;
    use crate::{
        GRAPH_UI_NODE_PIN, GraphScene, InheritedInputDeclaration, InputDeclaration,
        OutputDeclaration, ValueDeclaration, graph_interface,
    };
    use slots::prelude::{FrequencyValue, NumberValue, Value};
    use slots::{BoundTypes, ClockRole, EditingSpec, InheritedRole};

    const CHILD_ID: SceneId = SceneId::from_raw(30);
    const PREDICATE_ID: SceneId = SceneId::from_raw(31);
    const FILTER_ID: SceneId = SceneId::from_raw(32);
    const X_GREATER_THAN_Y_ID: SceneId = SceneId::from_raw(33);

    fn number_input(label: &str, id: &str) -> UiNode {
        let input = InputDeclaration {
            id: super::id(id),
            label: label.to_owned(),
            slot_type: SlotType::single(ValueType::Number),
            editing_spec: EditingSpec::default(),
            archetype_part: None,
        };
        ui_node_of(UiNodeKind::Input(input), &format!("{label} input"))
    }

    fn output(label: &str, value_type: ValueType) -> UiNode {
        let output = OutputDeclaration {
            id: super::id(label),
            label: label.to_owned(),
            slot_type: SlotType::single(value_type),
            archetype_part: None,
        };
        ui_node_of(UiNodeKind::Output(output), &format!("{label} output"))
    }

    /// A wire from the one pin of an Input UiNode, or into that of an
    /// Output UiNode.
    fn from_input(from: usize, to: usize, input: &str) -> UiConnection {
        connection(from, GRAPH_UI_NODE_PIN, to, input)
    }

    fn into_output(from: usize, output: &str, to: usize) -> UiConnection {
        connection(from, output, to, GRAPH_UI_NODE_PIN)
    }

    /// Takes a number `x`, which it gives on as `out`, through
    /// Takes number.
    fn child_graph() -> UiGraph {
        UiGraph {
            scene: GRAPH_ID,
            nodes: vec![
                number_input("x", "x"),
                ui_node(TAKES_NUMBER_ID, "takes number"),
                output("out", ValueType::Number),
            ],
            connections: vec![from_input(0, 1, "x"), into_output(1, "out", 2)],
        }
    }

    fn with_scene(mut scenes: Scenes, id: SceneId, graph: UiGraph) -> Scenes {
        let scene = GraphScene::new(graph, scenes.clone());
        scenes.insert_keeping_compiles(Scene::from_source(
            id,
            "graph scene",
            SceneHashes::of_whole_source(0),
            scene,
        ));
        scenes
    }

    /// An Input's default and soft range re-derive the interface and
    /// compile nothing again; its label recompiles.
    #[test]
    fn only_a_compiled_field_moves_the_compile_hash() {
        let graph = child_graph();
        let edited = |edit: &dyn Fn(&mut UiNode, &mut InputDeclaration)| {
            let mut graph = child_graph();
            let node = &mut graph.nodes[0];
            let UiNodeKind::Input(mut input) = node.kind.clone() else {
                panic!("the first UiNode of the child graph is its Input");
            };
            edit(node, &mut input);
            node.kind = UiNodeKind::Input(input);
            graph
        };
        let interface_only_edits = [
            edited(&|node, _| {
                node.input_default = Some(Value::Number(NumberValue(2.0)));
            }),
            edited(&|_, input| {
                input.editing_spec = EditingSpec::of_soft_range(-1.0, 1.0);
            }),
        ];
        for edited in interface_only_edits {
            assert_eq!(edited.compile_hash(), graph.compile_hash());
            assert_ne!(edited.interface_only_hash(), graph.interface_only_hash());
        }

        let relabelled = edited(&|_, input| input.label = "renamed".to_owned());
        assert_ne!(relabelled.compile_hash(), graph.compile_hash());
    }

    /// The soft range an Input UiNode shows is presentation only, which no compile hash covers:
    /// a caller wiring a percentage into it converts it the same whatever that range.
    #[test]
    fn an_input_s_soft_range_leaves_its_callers_conversion_unchanged() {
        let child_showing = |min, max| {
            let mut graph = child_graph();
            let UiNodeKind::Input(input) = &mut graph.nodes[0].kind else {
                panic!("the first UiNode of the child graph is its Input");
            };
            input.editing_spec = EditingSpec::of_soft_range(min, max);
            graph
        };
        let parent = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![
                    ui_node(TAKES_LEVEL_ID, "takes level"),
                    ui_node(CHILD_ID, "child"),
                ],
                connections: vec![connection(0, "out", 1, "x")],
            },
            shown: UiNodeIndex(1),
        };
        let conversion_with = |child| {
            let scenes = with_scene(number_scenes(), CHILD_ID, child);
            conversion_into_against(&parent, "child", &scenes).conversion
        };
        assert_eq!(
            conversion_with(child_showing(2.0, 10.0)),
            conversion_with(child_showing(0.0, 1.0))
        );
    }

    /// Its inputs and outputs, each sorted by label, keep their ids
    /// when relabelled: a parent's wires name them by those.
    #[test]
    fn a_graph_declares_its_input_and_output_ui_nodes_sorted_by_label() {
        let mut graph = UiGraph {
            scene: GRAPH_ID,
            nodes: vec![
                number_input("speed", "speed"),
                ui_node(FIVE_ID, "five"),
                number_input("amount", "amount"),
                output("out", ValueType::Number),
            ],
            connections: Vec::new(),
        };
        let ids = |graph: &UiGraph| -> Vec<String> {
            graph_interface(graph, &number_scenes())
                .unwrap()
                .inputs
                .iter()
                .map(|input| input.contract.id.to_string())
                .collect()
        };
        assert_eq!(ids(&graph), ["amount", "speed"]);
        let UiNodeKind::Input(speed) = &mut graph.nodes[0].kind else {
            panic!("the first UiNode is an Input");
        };
        speed.label = "a speed".to_owned();
        assert_eq!(ids(&graph), ["speed", "amount"]);
        let interface = graph_interface(&graph, &number_scenes()).unwrap();
        assert_eq!(interface.inputs[0].label(Dimension::Two), "a speed");
        assert_eq!(interface.outputs[0].contract.id.as_str(), "out");
    }

    /// Placed in another graph, the child is called with what is
    /// wired into its input, which its Input UiNode gives on.
    #[test]
    fn a_graph_placed_in_another_compiles_and_its_input_reaches_the_child() {
        let scenes = with_scene(number_scenes(), CHILD_ID, child_graph());
        let parent = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![ui_node(FIVE_ID, "five"), ui_node(CHILD_ID, "child")],
                connections: vec![connection(0, "n", 1, "x")],
            },
            shown: UiNodeIndex(1),
        };
        let executable = compile_against(&parent, &scenes).unwrap();
        let function = executable.entry_function();
        let call_labelled = |function: &DataFunction, label: &str| {
            function
                .code
                .operations
                .iter()
                .enumerate()
                .find_map(|(index, operation)| match operation {
                    Operation::Call(call) if function.label(OpIndex(index)) == Some(label) => {
                        Some((OpIndex(index), call.clone()))
                    }
                    _ => None,
                })
                .unwrap()
        };
        let (five, _) = call_labelled(function, "five");
        let (_, child) = call_labelled(function, "child");
        assert_eq!(arguments(&child), [output_of(five, 0)]);

        let compiled = scenes
            .get(CHILD_ID)
            .unwrap()
            .callee_for(&BoundSlots::default());
        let child_executable = &compiled.compiled().unwrap().executable;
        let (_, takes_number) = call_labelled(child_executable.entry_function(), "takes number");
        assert_eq!(arguments(&takes_number), [Operand::Parameter(0)]);
    }

    /// Built as a scene, an Output UiNode nothing is wired into is the
    /// user's to fix, on it.
    #[test]
    fn an_output_with_nothing_wired_into_it_is_an_error_on_its_ui_node() {
        let graph = UiGraph {
            scene: GRAPH_ID,
            nodes: vec![number_input("x", "x"), output("out", ValueType::Number)],
            connections: Vec::new(),
        };
        let interface = graph_interface(&graph, &number_scenes()).unwrap();
        let error = build_scene_graph(&graph, &number_scenes(), &interface, &BoundSlots::default())
            .unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::User);
        assert_eq!(error.find::<NodeId>(), Some(&graph.nodes[1].id));
    }

    const PNG_ID: SceneId = SceneId::from_raw(34);
    const HDR_ID: SceneId = SceneId::from_raw(35);

    /// [`scenes`], and a PNG and an HDR file, never read: a compile
    /// only names their paths.
    fn image_scenes() -> Scenes {
        let mut scenes = scenes();
        for (id, file) in [(PNG_ID, "photo.png"), (HDR_ID, "sky.hdr")] {
            let source = image_file::ImageSource {
                image: scene_format::FileOnDisk {
                    path: file.into(),
                    content_hash: None,
                },
            };
            scenes.insert_keeping_compiles(Scene::from_source(
                id,
                file,
                SceneHashes::of_whole_source(0),
                source,
            ));
        }
        scenes
    }

    fn image_output() -> UiNode {
        let output = OutputDeclaration {
            id: super::id("image"),
            label: "image".to_owned(),
            slot_type: SlotType::RADIANCE_IMAGE,
            archetype_part: None,
        };
        ui_node_of(UiNodeKind::Output(output), "image output")
    }

    fn image_input() -> UiNode {
        let input = InputDeclaration {
            id: super::id("source"),
            label: "source".to_owned(),
            slot_type: SlotType::RADIANCE_IMAGE,
            editing_spec: EditingSpec::default(),
            archetype_part: None,
        };
        ui_node_of(UiNodeKind::Input(input), "source input")
    }

    /// The ValueType of the one output of the graph scene `id` of `scenes`,
    /// at a placement wiring an image of `wired` into its image input.
    fn output_value_type(scenes: &Scenes, id: SceneId, wired: ValueType) -> ValueType {
        let interface = scenes.interface(id).unwrap();
        let bound_types = interface
            .bind(None, |_| {
                Some(slots::Arriving::encoding_unknown(SlotType::Leaf(
                    slots::LeafType::image(wired),
                )))
            })
            .unwrap();
        let bound = interface.outputs[0]
            .contract
            .bound_type(&bound_types)
            .unwrap();
        *bound.as_leaf().unwrap().value_type()
    }

    /// A graph showing a PNG, or an ISF, gives a `Color`, one showing an
    /// HDR file `Radiance`, whatever it is placed with; one showing what
    /// its image input received, through an ISF reading it whole or as
    /// it is, the ValueType it is placed with or the ISF's.
    #[test]
    fn a_graph_s_image_output_gives_the_colour_kind_wired_into_its_output_ui_node() {
        let showing = |producer: UiNode, from_input: bool| {
            let mut nodes = vec![producer, image_output()];
            let mut connections = vec![wire(0, 1, GRAPH_UI_NODE_PIN)];
            if from_input {
                nodes.push(image_input());
                connections = vec![from_input_into(2, 0), into_output(0, "image", 1)];
            }
            let graph = UiGraph {
                scene: GRAPH_ID,
                nodes,
                connections,
            };
            with_scene(image_scenes(), CHILD_ID, graph)
        };
        for (case, scenes, placed_with_color, placed_with_radiance) in [
            (
                "a PNG",
                showing(ui_node(PNG_ID, "photo"), false),
                ValueType::Color,
                ValueType::Color,
            ),
            (
                "an HDR file",
                showing(ui_node(HDR_ID, "sky"), false),
                ValueType::Radiance,
                ValueType::Radiance,
            ),
            (
                "an ISF of its input",
                showing(ui_node(POST_ID, "post"), true),
                ValueType::Color,
                ValueType::Color,
            ),
        ] {
            assert_eq!(
                output_value_type(&scenes, CHILD_ID, ValueType::Color),
                placed_with_color,
                "{case}"
            );
            assert_eq!(
                output_value_type(&scenes, CHILD_ID, ValueType::Radiance),
                placed_with_radiance,
                "{case}"
            );
        }
        let passing_through = UiGraph {
            scene: GRAPH_ID,
            nodes: vec![image_input(), image_output()],
            connections: vec![from_input(0, 1, GRAPH_UI_NODE_PIN)],
        };
        let scenes = with_scene(image_scenes(), CHILD_ID, passing_through);
        assert_eq!(
            output_value_type(&scenes, CHILD_ID, ValueType::Color),
            ValueType::Color
        );
        assert_eq!(
            output_value_type(&scenes, CHILD_ID, ValueType::Radiance),
            ValueType::Radiance
        );
    }

    /// A graph's image input takes an image in the encoding it arrives
    /// in: an 8-bit PNG enters as it is, not converted to a float.
    #[test]
    fn a_graph_s_image_input_takes_an_8_bit_image_as_it_arrives() {
        let passing_through = UiGraph {
            scene: GRAPH_ID,
            nodes: vec![image_input(), image_output()],
            connections: vec![from_input(0, 1, GRAPH_UI_NODE_PIN)],
        };
        let scenes = with_scene(image_scenes(), CHILD_ID, passing_through);
        let interface = scenes.interface(CHILD_ID).unwrap();
        let bound_types = interface
            .bind(None, |_| {
                Some(slots::Arriving::encoding_unknown(SlotType::Leaf(
                    slots::LeafType::image(ValueType::Color),
                )))
            })
            .unwrap();
        let accepts = interface.inputs[0]
            .contract
            .bound_leaf_accepts(&bound_types)
            .unwrap();
        let png = slots::Held::Stored(slots::Stored::SRGB_U8_STRAIGHT);
        assert_eq!(
            accepts[0]
                .1
                .adaptation(&ValueType::Color, Some(&png), None)
                .unwrap(),
            slots::InputAdaptation::None
        );
    }

    /// A wire from the image Input at `from` into the image input of
    /// the ISF at `to`.
    fn from_input_into(from: usize, to: usize) -> UiConnection {
        from_input(from, to, "input_image")
    }

    /// How the root shows `Radiance` as a `Color` when it fits the
    /// output of `previewed`: `None` when it shows no `Radiance`.
    fn root_shows_radiance_as(
        previewed: &Previewed,
        scenes: &Scenes,
    ) -> Option<slots::RadianceToColor> {
        let executable = compile_against(previewed, scenes).unwrap();
        let entry = executable.entry_function();
        (entry.code.operations.iter().enumerate())
            .find_map(|(index, operation)| match operation {
                Operation::ConvertImage(convert)
                    if entry.label(OpIndex(index)) == Some("Fit to the render size") =>
                {
                    Some(convert.losses.radiance)
                }
                _ => None,
            })
            .unwrap()
    }

    /// Placed in a root, a graph showing a PNG is shown as it is, one
    /// showing an HDR file tonemapped: the root decides it from the
    /// ValueType the graph declares.
    #[test]
    fn a_placed_graph_scene_is_tonemapped_at_the_root_only_when_it_gives_radiance() {
        for (case, image, tonemapped) in [("a PNG", PNG_ID, false), ("an HDR file", HDR_ID, true)] {
            let child = UiGraph {
                scene: GRAPH_ID,
                nodes: vec![ui_node(image, "image"), image_output()],
                connections: vec![wire(0, 1, GRAPH_UI_NODE_PIN)],
            };
            let scenes = with_scene(image_scenes(), CHILD_ID, child);
            let root = Previewed {
                graph: UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![ui_node(CHILD_ID, "child")],
                    connections: Vec::new(),
                },
                shown: UiNodeIndex(0),
            };
            assert_eq!(
                root_shows_radiance_as(&root, &scenes).is_some(),
                tonemapped,
                "{case}"
            );
        }
    }

    fn number_value(label: &str) -> UiNode {
        let value = ValueDeclaration {
            label: label.to_owned(),
            slot_type: SlotType::single(ValueType::Number),
            editing_spec: EditingSpec::default(),
        };
        ui_node_of(UiNodeKind::Value(value), &format!("{label} value"))
    }

    fn time_input() -> UiNode {
        let input = InheritedInputDeclaration {
            role: InheritedRole::Clock(ClockRole::CurrentTime),
        };
        ui_node_of(UiNodeKind::InheritedInput(input), "time input")
    }

    /// A Value UiNode is read through the entry of the value store
    /// of its input holding the value, as an unwired input is, at its
    /// type's default until the app writes it: the value is in no
    /// UiNode's kind, so editing it recompiles nothing.
    #[test]
    fn a_value_is_read_through_the_entry_of_its_own_input() {
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![number_value("speed"), ui_node(TAKES_NUMBER_ID, "takes")],
                connections: vec![from_input(0, 1, "x")],
            },
            shown: UiNodeIndex(1),
        };
        let executable = compile_against(&previewed, &number_scenes()).unwrap();
        let key = own_ui_node_value_key(GRAPH_ID, previewed.graph.nodes[0].id);
        assert_eq!(
            key,
            ValueKey::UnwiredNodeInput {
                scene: GRAPH_ID,
                node: previewed.graph.nodes[0].id,
                slot: SlotPath::of_slot(crate::value_input_id()),
            }
        );
        let reads = executable.stored_reads().unwrap();
        let read = reads.iter().find(|read| read.key == key).unwrap();
        assert_eq!(read.declaration.default, Value::Number(NumberValue(0.0)));
    }

    /// No wire feeds a Value's value: a document holding one anyway
    /// (a peer's merge, a script) does not build.
    #[test]
    fn a_wire_into_a_value_s_own_input_is_an_error() {
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![
                    number_value("speed"),
                    number_value("into"),
                    ui_node(TAKES_NUMBER_ID, "takes"),
                ],
                connections: vec![
                    connection(0, GRAPH_UI_NODE_PIN, 1, crate::VALUE_INPUT),
                    from_input(1, 2, "x"),
                ],
            },
            shown: UiNodeIndex(2),
        };
        let error = compile_against(&previewed, &number_scenes()).unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::User);
    }

    /// Reads the time the graph is called with, which it gives as
    /// `now`.
    fn clock_graph() -> UiGraph {
        UiGraph {
            scene: GRAPH_ID,
            nodes: vec![time_input(), output("now", ValueType::TimePoint)],
            connections: vec![into_output(0, GRAPH_UI_NODE_PIN, 1)],
        }
    }

    /// A Time Input UiNode adds the time to its graph's inputs,
    /// which a graph placing it forwards from its own caller: the
    /// root reads it from the driver.
    #[test]
    fn a_time_input_reads_the_time_forwarded_from_the_graph_placing_it() {
        let scenes = with_scene(number_scenes(), CHILD_ID, clock_graph());
        let interface = scenes.interface(CHILD_ID).unwrap();
        let current_time = InheritedRole::Clock(ClockRole::CurrentTime);
        assert!(interface.inputs.iter().any(|input| {
            input.contract.role == Some(slots::Role::Inherited(current_time.clone()))
        }));

        let parent = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![ui_node(CHILD_ID, "child")],
                connections: Vec::new(),
            },
            shown: UiNodeIndex(0),
        };
        let executable = compile_against(&parent, &scenes).unwrap();
        let parameters = &executable.entry_function().code.parameters;
        assert!(parameters.values().any(|parameter| {
            parameter.role == Some(slots::Role::Inherited(current_time.clone()))
        }));
    }

    /// The inherited inputs a graph declares are those its lowering
    /// reads, whatever reads them - a Time Input, a placed scene's
    /// role input or its image input left unwired, a UiNode at a rate
    /// of its own - and only for what its Output depends on.
    #[test]
    fn a_graph_declares_each_inherited_input_its_lowering_reads() {
        let image_output = || {
            let output = OutputDeclaration {
                id: super::id("image"),
                label: "image".to_owned(),
                slot_type: SlotType::RADIANCE_IMAGE,
                archetype_part: None,
            };
            ui_node_of(UiNodeKind::Output(output), "image output")
        };
        let at_fixed_rate = || {
            let mut node = ui_node(GENERATOR_ID, "generator");
            node.update_rate = UpdateRate::Fixed {
                rate: FrequencyValue(10.0),
                max_ticks_per_frame: None,
            };
            node
        };
        let at_a_min_rate = || {
            let mut node = ui_node(GENERATOR_ID, "generator");
            node.update_rate = UpdateRate::Min {
                rate: FrequencyValue(240.0),
                max_substeps_per_frame: None,
            };
            node
        };
        let time = InheritedRole::Clock(ClockRole::CurrentTime);
        let cases = [
            (
                "a Time Input",
                vec![time_input(), output("now", ValueType::TimePoint)],
                vec![into_output(0, GRAPH_UI_NODE_PIN, 1)],
                vec![time.clone()],
            ),
            (
                "a scene reading the time, its image input unwired",
                vec![ui_node(TRAIL_ID, "trail"), image_output()],
                vec![into_output(0, "image", 1)],
                vec![time.clone(), InheritedRole::render_size()],
            ),
            (
                "a scene at a fixed rate",
                vec![at_fixed_rate(), image_output()],
                vec![into_output(0, "image", 1)],
                vec![
                    time.clone(),
                    InheritedRole::Clock(ClockRole::TimeJump),
                    InheritedRole::render_size(),
                ],
            ),
            (
                "a scene every frame, at a minimum rate",
                vec![at_a_min_rate(), image_output()],
                vec![into_output(0, "image", 1)],
                vec![
                    time.clone(),
                    InheritedRole::Clock(ClockRole::FrameDelta),
                    InheritedRole::Clock(ClockRole::FrameRate),
                    InheritedRole::Clock(ClockRole::TimeJump),
                    InheritedRole::render_size(),
                ],
            ),
            (
                "a Time Input no Output depends on",
                vec![
                    time_input(),
                    ui_node(GENERATOR_ID, "generator"),
                    image_output(),
                ],
                vec![into_output(1, "image", 2)],
                vec![InheritedRole::render_size()],
            ),
        ];
        for (case, nodes, connections, mut expected) in cases {
            let graph = UiGraph {
                scene: GRAPH_ID,
                nodes,
                connections,
            };
            let interface = graph_interface(&graph, &scenes()).unwrap();
            let mut declared: Vec<InheritedRole> = interface
                .inputs
                .iter()
                .filter_map(|input| input.contract.role.as_ref()?.inherited().cloned())
                .collect();
            declared.sort_by_key(InheritedRole::slot_id);
            expected.sort_by_key(InheritedRole::slot_id);
            assert_eq!(declared, expected, "{case}");
            build_scene_graph(&graph, &scenes(), &interface, &BoundSlots::default())
                .unwrap_or_else(|error| panic!("{case}: {error}"));
        }
    }

    /// A role the lowering reads that the interface leaves out would
    /// make each call pass one argument too few: our bug, said so.
    #[test]
    fn a_role_read_but_not_declared_is_an_internal_error() {
        let mut graph = HirGraph::new();
        graph.role_parameter(&InheritedRole::CurrentDate);
        let interface = Interface {
            inputs: Vec::new(),
            outputs: Vec::new(),
        };
        let error = verify_reads_only_declared_roles(&graph, &interface).unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::Internal);
    }

    /// A wire into the pin of an inherited input overrides it: the
    /// graph placing the scene no longer inherits it.
    #[test]
    fn a_wired_inherited_input_is_not_forwarded() {
        let scenes = with_scene(number_scenes(), CHILD_ID, clock_graph());
        let now = ValueDeclaration {
            label: "now".to_owned(),
            slot_type: SlotType::single(ValueType::TimePoint),
            editing_spec: EditingSpec::default(),
        };
        let current_time = InheritedRole::Clock(ClockRole::CurrentTime);
        let parent = UiGraph {
            scene: GRAPH_ID,
            nodes: vec![
                ui_node_of(UiNodeKind::Value(now), "now"),
                ui_node(CHILD_ID, "child"),
            ],
            connections: vec![from_input(0, 1, current_time.slot_id().as_str())],
        };
        let interface = graph_interface(&parent, &scenes).unwrap();
        assert!(interface.inputs.is_empty());
        compile_against(
            &Previewed {
                graph: parent,
                shown: UiNodeIndex(1),
            },
            &scenes,
        )
        .unwrap();
    }

    /// Whether a row's `x` is greater than itself: a predicate a
    /// Filter of a Table holding a number `x` picks.
    fn predicate_graph() -> UiGraph {
        UiGraph {
            scene: GRAPH_ID,
            nodes: vec![
                number_input("x", "x"),
                ui_node(X_GREATER_THAN_Y_ID, "x greater than y"),
                output("keep", ValueType::Bool),
            ],
            connections: vec![
                from_input(0, 1, "x"),
                from_input(0, 1, "y"),
                into_output(1, "passes", 2),
            ],
        }
    }

    /// The scenes of a Filter of the rows of `ROWS_ID`, and of its predicate.
    fn filter_scenes() -> Scenes {
        let mut scenes = number_scenes();
        for (id, built_in) in [
            (FILTER_ID, "table.filter"),
            (X_GREATER_THAN_Y_ID, "test.x_greater_than_y"),
        ] {
            let source = crate::BuiltInSource {
                id: built_in.to_owned(),
            };
            scenes.insert_keeping_compiles(Scene::from_source(
                id,
                built_in,
                SceneHashes::of_whole_source(0),
                source,
            ));
        }
        with_scene(scenes, PREDICATE_ID, predicate_graph())
    }

    /// A UiNode wired into a Filter's predicate is called as it on each row, never placed on
    /// its own: a scene passed by wire, as a pick is.
    #[test]
    fn a_scene_wired_into_a_function_input_is_called_as_it() {
        let scenes = filter_scenes();
        let filtered = |connections| Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![
                    ui_node(ROWS_ID, "rows"),
                    ui_node(FILTER_ID, "filter"),
                    ui_node(PREDICATE_ID, "predicate"),
                    number_value("threshold"),
                ],
                connections,
            },
            shown: UiNodeIndex(1),
        };
        let wired = vec![
            connection(0, "rows", 1, "table"),
            connection(2, "keep", 1, "predicate"),
        ];
        compile_against(&filtered(wired.clone()), &scenes).unwrap();
        // Its own inputs are its arguments, which the rows give: a wire into one is refused.
        let mut capturing = wired;
        capturing.push(connection(3, GRAPH_UI_NODE_PIN, 2, "x"));
        assert!(compile_against(&filtered(capturing), &scenes).is_err());
    }

    /// A graph of number inputs giving a Bool fits a Filter's
    /// predicate, and the Filter calls it on each row.
    #[test]
    fn a_graph_giving_a_bool_is_a_filters_predicate() {
        let scenes = filter_scenes();

        let predicate = scenes.interface(PREDICATE_ID).unwrap();
        let filter = scenes.interface(FILTER_ID).unwrap();
        let rows = scenes.interface(ROWS_ID).unwrap().outputs[0]
            .contract
            .slot_type();
        let bound = BoundTypes::binding(id("table"), rows);
        let (_, signature) = filter.function_inputs().next().unwrap();
        signature.fit(predicate, &bound).unwrap();

        let filter_node = ui_node(FILTER_ID, "filter");
        let predicate_node = owned_by(&filter_node, "predicate", PREDICATE_ID, "predicate");
        let filtered = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![ui_node(ROWS_ID, "rows"), filter_node, predicate_node],
                connections: vec![
                    connection(0, "rows", 1, "table"),
                    connection(2, "keep", 1, "predicate"),
                ],
            },
            shown: UiNodeIndex(1),
        };
        compile_against(&filtered, &scenes).unwrap();
    }
}
