use super::*;
use crate::{
    AcceptedEncodings, Arriving, BundleContract, Dimension, ElementRole, Encoding,
    OutputSlotContract, ProducedEncoding, Role,
};

fn id(text: &str) -> SlotId {
    SlotId::new(text).unwrap()
}

fn input(name: &str, value_type: ValueType) -> InputSlot {
    InputSlot::new(InputSlotContract::new(
        id(name),
        LeafType::single(value_type),
        AcceptedEncodings::only(Encoding::Number),
    ))
}

fn output(name: &str, value_type: ValueType) -> OutputSlot {
    OutputSlot::new(OutputSlotContract::new(
        id(name),
        LeafType::single(value_type),
        ProducedEncoding::AtRuntime,
    ))
}

/// Takes `inputs`, numbers, and gives one Bool.
fn predicate(inputs: &[&str]) -> Interface {
    Interface {
        inputs: inputs
            .iter()
            .map(|name| input(name, ValueType::Number))
            .collect(),
        outputs: vec![output("passes", ValueType::Bool)],
    }
}

fn column(name: &str, value_type: ValueType, role: Option<ElementRole>) -> Member {
    Member {
        id: id(name),
        slot_type: SlotType::column_of(value_type),
        role: role.map(Role::Element),
    }
}

fn table_of(columns: Vec<Member>) -> SlotType {
    SlotType::bundle(Table::new(columns, vec![]).unwrap())
}

/// A Table of a number `size` and a text `label`, both unroled.
fn sizes_and_labels() -> SlotType {
    table_of(vec![
        column("size", ValueType::Number, None),
        column("label", ValueType::Text, None),
    ])
}

/// A Filter: any Table, its predicate called on each row.
fn filter() -> Interface {
    let any_table =
        InputSlotContract::bundle(id("table"), BundleContract::new(Vec::new(), true).unwrap())
            .generic();
    let kept = OutputSlotContract::same_as(id("kept"), &any_table);
    Interface {
        inputs: vec![
            InputSlot::new(any_table),
            InputSlot::new(predicate_input(ValueType::Bool)),
        ],
        outputs: vec![OutputSlot::new(kept)],
    }
}

/// Takes a scene called on each row of `table`, giving a `returns`.
fn predicate_input(returns: ValueType) -> InputSlotContract {
    InputSlotContract::new(
        id("predicate"),
        LeafType::single(returns),
        AcceptedEncodings::only(Encoding::Bool),
    )
    .called_on_rows_of(id("table"))
}

/// The Filter's types, its Table input bound to `table`.
fn bound_to(table: &SlotType) -> BoundTypes {
    filter()
        .bind(None, |slot| {
            (*slot == id("table")).then(|| Arriving::encoding_unknown(table.clone()))
        })
        .unwrap()
}

fn fit(candidate: &Interface, table: &SlotType) -> Result<BoundTypes> {
    predicate_input(ValueType::Bool).bound_types_called_on_rows(candidate, &bound_to(table))
}

/// The column each input of `candidate` reads in `table`, by id.
fn columns_read_by(candidate: &Interface, table: &SlotType) -> Result<Vec<SlotId>> {
    let reading: Vec<&SlotId> = (candidate.inputs.iter())
        .map(|input| &input.contract.id)
        .collect();
    let rows = table.as_table().unwrap();
    let read = candidate.rows_read(&rows, &reading)?;
    Ok(reading
        .iter()
        .map(|input| {
            let leaf = read[*input].column_leaf;
            let column = (rows.members().iter())
                .find(|member| rows.leaf_of(member).unwrap() == leaf)
                .unwrap();
            column.id.clone()
        })
        .collect())
}

/// Bound to a Table, the predicate takes a function of its columns, one parameter per column.
#[test]
fn a_predicate_input_is_bound_to_a_function_of_the_table_s_columns() {
    let bound = bound_to(&sizes_and_labels());
    let Some(SlotType::Leaf(leaf)) = bound.type_of(&id("predicate")) else {
        panic!("the predicate is bound to a leaf");
    };
    let Form::Function { parameters } = leaf.form() else {
        panic!("the predicate is bound to a function, not {leaf:?}");
    };
    let value_types: Vec<ValueType> = parameters.value_types().collect();
    assert_eq!(value_types, [ValueType::Number, ValueType::Text]);
}

#[test]
fn a_scene_reading_some_columns_of_the_row_fits() {
    fit(&predicate(&["x"]), &sizes_and_labels()).unwrap();
    let mut both = predicate(&["x"]);
    both.inputs.push(input("name", ValueType::Text));
    fit(&both, &sizes_and_labels()).unwrap();
}

/// A scene reading a value no column holds does not fit.
#[test]
fn a_scene_reading_a_value_the_row_lacks_does_not_fit() {
    let mut colour = predicate(&[]);
    colour.inputs.push(input("tint", ValueType::Color));
    let missing = fit(&colour, &sizes_and_labels());
    assert_eq!(missing.unwrap_err().kind(), utils::ErrorKind::User);
    // Two inputs of numbers, for one column of them.
    assert!(fit(&predicate(&["x", "y"]), &sizes_and_labels()).is_err());
}

/// A scene giving a Bool fits where a number is asked, as one giving a number does.
#[test]
fn a_scene_giving_a_subtype_fits() {
    let gives_a_number = predicate_input(ValueType::Number);
    let bound = bound_to(&sizes_and_labels());
    let mut number = predicate(&["x"]);
    number.outputs = vec![output("doubled", ValueType::Number)];
    gives_a_number
        .bound_types_called_on_rows(&number, &bound)
        .unwrap();
    (gives_a_number.bound_types_called_on_rows(&predicate(&["x"]), &bound)).unwrap();
}

#[test]
fn a_scene_giving_another_type_does_not_fit() {
    let mut number = predicate(&["x"]);
    number.outputs = vec![output("passes", ValueType::Number)];
    assert!(fit(&number, &sizes_and_labels()).is_err());
    let mut two = predicate(&["x"]);
    two.outputs.push(output("also", ValueType::Bool));
    assert!(fit(&two, &sizes_and_labels()).is_err());
}

/// A Brick computes its outputs by code alone, which nothing runs once per row yet: refused as
/// unsupported, with its reason, whatever it reads and gives.
#[test]
fn a_scene_of_code_alone_is_refused_with_its_reason() {
    let mut brick = predicate(&["x"]);
    let output = &mut brick.outputs[0].contract;
    let leaf = output.leaf_in(Dimension::Two).unwrap().slot_type.clone();
    *output = OutputSlotContract::computed_by_code(output.id.clone(), leaf, Encoding::Bool);
    let refused = fit(&brick, &sizes_and_labels()).unwrap_err();
    assert_eq!(refused.kind(), utils::ErrorKind::Unsupported);
    assert!(!refused.fixes().is_empty());
}

/// Before a Table is wired, its row is unknown: any scene reading single values fits, one taking
/// a whole image does not.
#[test]
fn an_unbound_row_takes_any_single_value() {
    let unbound = BoundTypes::default();
    let predicate_input = predicate_input(ValueType::Bool);
    (predicate_input.bound_types_called_on_rows(&predicate(&["anything"]), &unbound)).unwrap();
    let mut image = predicate(&[]);
    image.inputs.push(InputSlot::new(InputSlotContract::new(
        id("image"),
        LeafType::RADIANCE_IMAGE,
        AcceptedEncodings::only(Encoding::SRGB_STRAIGHT_IN_RANGE),
    )));
    assert!(
        predicate_input
            .bound_types_called_on_rows(&image, &unbound)
            .is_err()
    );
}

#[test]
fn an_input_is_called_on_the_rows_of_a_generic_table_input() {
    filter().verify().unwrap();
    let mut of_an_output = filter();
    of_an_output.inputs[1].contract = of_an_output.inputs[1]
        .contract
        .clone()
        .called_on_rows_of(id("kept"));
    assert!(of_an_output.verify().is_err());
}

/// The inputs of a scene called on each row read the columns playing their roles, the others the
/// unroled columns of their type, paired in order, whatever the names: an input that could read
/// either of two unroled columns is ambiguous, never told apart by name.
#[test]
fn a_scene_s_inputs_are_matched_to_columns_by_role_then_by_type_never_by_name() {
    let two_numbers = table_of(vec![
        column("weight", ValueType::Number, None),
        column("size", ValueType::Number, None),
    ]);
    let named_after_a_column = predicate(&["size"]);
    assert!(fit(&named_after_a_column, &two_numbers).is_err());
    assert_eq!(
        columns_read_by(&predicate(&["size", "weight"]), &two_numbers).unwrap(),
        [id("weight"), id("size")]
    );

    let one_roled = table_of(vec![
        column("weight", ValueType::Number, None),
        column("opacity", ValueType::Number, Some(ElementRole::Opacity)),
    ]);
    let mut reads_both = predicate(&["opacity"]);
    reads_both.inputs.push(InputSlot::new(
        input("alpha", ValueType::Number)
            .contract
            .with_role(Role::Element(ElementRole::Opacity)),
    ));
    assert_eq!(
        columns_read_by(&reads_both, &one_roled).unwrap(),
        [id("weight"), id("opacity")]
    );
}

/// A column playing a role no input claims is read by an input of its type playing none: a
/// Table's only colour column, its role guessed from its name `color`.
#[test]
fn an_unroled_input_reads_a_column_playing_a_role_no_input_claims() {
    let colors = table_of(vec![
        column("size", ValueType::Number, None),
        Member::deducing_role(id("color"), SlotType::column_of(ValueType::Color)),
    ]);
    let mut reads_a_colour = predicate(&[]);
    reads_a_colour.inputs.push(input("c", ValueType::Color));
    assert_eq!(
        columns_read_by(&reads_a_colour, &colors).unwrap(),
        [id("color")]
    );
    // An unroled column of its type is read first: the role sets the other apart.
    let both = table_of(vec![
        Member::deducing_role(id("color"), SlotType::column_of(ValueType::Color)),
        column("tint", ValueType::Color, None),
    ]);
    assert_eq!(
        columns_read_by(&reads_a_colour, &both).unwrap(),
        [id("tint")]
    );
}
