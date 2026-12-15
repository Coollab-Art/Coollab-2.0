//! What names an op (`OpOrigin`) is no part of its function's identity, so
//! it never locates a UiNode: the call path does.

use super::*;
use crate::UiNodePath;

/// A function reading the file at the path it is called with, its op
/// labelled `label`.
fn reading_a_file(label: &str) -> DataFunction {
    DataFunction {
        code: DataFunctionCode {
            operations: vec![load_file(Operand::Parameter(0))],
            parameters: BTreeMap::from([(0, Parameter::new(DataType::PATH))]),
            outputs: vec![DataFunctionOutput::untyped(output_of(0))],
            ..DataFunctionCode::default()
        },
        origins: vec![OpOrigin {
            label: Some(label.to_owned()),
            ui_node: None,
        }],
    }
}

/// A call `node` places of `function`, reading the file at `path`.
fn placed(function: DataFunctionId, path: Operand, node: u64) -> Operation {
    Operation::Call(OpCall {
        function,
        arguments: vec![UntypedInputPin { from: path }],
        call_site: Some(UiNodePath::of_ui_node(AuthoredId::new(0, node))),
        rate: CallRate::EveryFrame,
    })
}

/// Two UiNodes placing functions identical but for their labels place one
/// function, whose ops are named by the first: an error raised in the
/// second placement is located on the second UiNode all the same.
#[test]
fn an_error_in_a_function_two_ui_nodes_share_is_located_on_the_one_it_was_raised_in() {
    let mut functions = ExecutableBuilder::new();
    let first = functions.add(reading_a_file("first")).unwrap();
    let second = functions.add(reading_a_file("second")).unwrap();
    assert_eq!(first, second);
    let mut pool = Pool::default();
    let existing = constant(
        &mut pool,
        Value::Path(PathValue::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/Cargo.toml"
        ))),
    );
    let missing = constant(
        &mut pool,
        Value::Path(PathValue::new("/this/file/does/not/exist.txt")),
    );
    let entry = DataFunctionCode {
        operations: vec![placed(first, existing, 1), placed(second, missing, 2)],
        constants: pool.constants,
        outputs: vec![
            DataFunctionOutput::untyped(output_of(0)),
            DataFunctionOutput::untyped(output_of(1)),
        ],
        ..DataFunctionCode::default()
    };
    // The warm-up reads the files, both paths being constants: the error
    // is instantiate's.
    let runtime = Runtime::new_headless().unwrap();
    let error = runtime
        .instantiate(Arc::new(functions.finish(entry).unwrap()))
        .unwrap_err();
    assert_eq!(error.find_all::<AuthoredId>(), [&AuthoredId::new(0, 2)]);
}
