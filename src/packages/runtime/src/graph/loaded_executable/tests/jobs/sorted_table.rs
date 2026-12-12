//! A Table read from the tables store, then sorted, each a job: what a `Live` pull shows while
//! they load.

use super::*;
use crate::tables::{ColumnCells, ColumnId, TableCells, TableCellsSource, TableId};
use slots::ValueType;
use slots::prelude::{BoolValue, TextValue};

const TABLE: TableId = TableId::from_raw(7);
const X: ColumnId = ColumnId::from_raw(1);

/// The column `X` of `TABLE`, its numbers sorted in a job.
fn sorted_column() -> Arc<Executable> {
    let mut pool = Pool::default();
    let key = constant(&mut pool, Value::Text(TextValue(X.to_string())));
    let descending = constant(&mut pool, Value::Bool(BoolValue(false)));
    let held = slots::LeafType::single(ValueType::Number)
        .column_storage()
        .unwrap();
    executable_of(DataFunctionCode {
        operations: vec![
            Operation::ReadTable(OpReadTable {
                source: TableCellsSource::Stored { table: TABLE },
                schema: vec![TableColumn {
                    id: X,
                    name: "x".to_owned(),
                    held,
                }],
            }),
            Operation::SortOrder(OpSortOrder {
                columns: vec![NamedColumn {
                    id: X.to_string(),
                    column: InputPin::new(output_of(0)),
                }],
                key: InputPin::new(key),
                descending: InputPin::new(descending),
                runs: SortRuns::InBackground,
            }),
            Operation::GatherElements(OpGatherElements {
                buffer: InputPin::new(output_of(0)),
                indices: InputPin::new(output_of(1)),
            }),
        ],
        constants: pool.constants,
        outputs: vec![DataFunctionOutput::untyped(output_of(2))],
        ..DataFunctionCode::default()
    })
}

fn set_x(simulation: &mut Simulation, x: &[&str]) {
    let held = slots::LeafType::single(ValueType::Number)
        .column_storage()
        .unwrap();
    let texts = x.iter().map(|cell| (*cell).to_owned()).collect();
    let cells = TableCells {
        row_count: x.len(),
        columns: [(X, ColumnCells { held, texts })].into(),
    };
    simulation.tables_mut().set(TABLE, cells);
}

/// Steps and renders one `Live` frame: the sorted column, none while nothing stands in for it,
/// and whether it was loading.
fn live_sorted(runtime: &mut Runtime, simulation: &mut Simulation) -> (Option<Vec<f64>>, bool) {
    runtime
        .step::<Live>(simulation, &roles_at(size()), None)
        .unwrap();
    let rendered = runtime
        .render::<Live>(simulation, &roles_at(size()), None)
        .unwrap();
    let loading = matches!(rendered, LiveEvaluation::Loading(_));
    let column = match rendered.into_value().as_slice() {
        [] => None,
        [Data::Buffer(column)] => Some(column.elements::<f64>().unwrap().to_vec()),
        other => panic!("the render gave {other:?}, not one column"),
    };
    (column, loading)
}

/// A row removed: the column is read again at once, the order sorted after it. The order from
/// before never gathers the column read since, which lacks the row it picks: what reads both
/// shows its own from before until the order is sorted again.
#[test]
fn a_frame_never_gathers_a_column_by_an_order_sorted_from_another() {
    let (mut runtime, spawner) = runtime_holding_jobs();
    let mut simulation = runtime.instantiate(sorted_column()).unwrap();
    set_x(&mut simulation, &["2", "1"]);
    let mut sorted = live_sorted(&mut runtime, &mut simulation);
    while sorted.1 {
        spawner.release();
        sorted = live_sorted(&mut runtime, &mut simulation);
    }
    assert_eq!(sorted.0, Some(vec![1.0, 2.0]));

    set_x(&mut simulation, &["2"]);
    // The read is pending.
    let before = (Some(vec![1.0, 2.0]), true);
    assert_eq!(live_sorted(&mut runtime, &mut simulation), before);
    spawner.release();
    // Read, but its order is pending.
    assert_eq!(live_sorted(&mut runtime, &mut simulation), before);
    spawner.release();
    let after = (Some(vec![2.0]), false);
    assert_eq!(live_sorted(&mut runtime, &mut simulation), after);
}
