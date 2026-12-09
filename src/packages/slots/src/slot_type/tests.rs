use super::*;
use crate::{ArchetypePart, ElementRole};

fn single(value_type: ValueType) -> LeafType {
    LeafType::single(value_type)
}

fn member(id: &str, slot_type: SlotType, role: Option<Role>) -> Member {
    Member {
        id: SlotId::new(id).unwrap(),
        slot_type,
        role,
    }
}

fn depth_member(id: &str) -> Member {
    member(id, SlotType::single(ValueType::Depth), None)
}

fn column(id: &str, value_type: ValueType, role: Option<Role>) -> Member {
    member(id, SlotType::Leaf(LeafType::list(value_type)), role)
}

fn position() -> Option<Role> {
    Some(Role::Element(ElementRole::Position))
}

fn table(columns: Vec<Member>, table_wide: Vec<Member>) -> Result<SlotType> {
    crate::Table::new(columns, table_wide).map(|table| table.slot_type())
}

/// A Table of no column is what "any Table" is: every Table is a subtype
/// of it, and nothing else is.
#[test]
fn every_table_is_a_subtype_of_the_empty_table() {
    let any_table = table(vec![], vec![]).unwrap();
    let positions = table(
        vec![member(
            "position",
            SlotType::column_of(ValueType::Vector2),
            position(),
        )],
        vec![],
    )
    .unwrap();
    assert!(positions.is_subtype_of(&any_table));
    let unshared = SlotType::bundle(Bundle::new(vec![depth_member("depth")], false).unwrap());
    assert!(!unshared.is_subtype_of(&any_table));
    assert!(!SlotType::single(ValueType::Number).is_subtype_of(&any_table));
}

#[test]
fn a_bundle_has_members_with_distinct_ids() {
    assert!(Bundle::new(vec![], false).is_err());
    assert!(Bundle::new(vec![depth_member("depth"), depth_member("depth")], false).is_err());
}

#[test]
fn a_bundle_without_a_member_it_is_asked_is_no_subtype() {
    let bundle = SlotType::bundle(Bundle::new(vec![depth_member("depth")], false).unwrap());
    let other = SlotType::bundle(Bundle::new(vec![depth_member("other")], false).unwrap());
    assert!(bundle.is_subtype_of(&bundle.clone().optional()));
    assert!(!bundle.clone().optional().is_subtype_of(&bundle));
    assert!(!bundle.is_subtype_of(&other));
}

/// A table with more columns fits a slot asking for fewer, its columns
/// found by role whatever their ids.
#[test]
fn a_bundle_matches_a_superset_of_members_by_role() {
    let particles = table(
        vec![
            column("where", ValueType::Position2D, position()),
            column(
                "speed",
                ValueType::Displacement2D,
                Some(Role::Element(ElementRole::Velocity)),
            ),
        ],
        vec![],
    )
    .unwrap();
    let positions = table(
        vec![column("position", ValueType::Vector2, position())],
        vec![],
    )
    .unwrap();
    assert!(particles.is_subtype_of(&positions));
    assert!(!positions.is_subtype_of(&particles));
}

/// Two members playing the role match nothing, even when one has the id
/// asked.
#[test]
fn an_ambiguous_role_matches_nothing() {
    let two_positions = table(
        vec![
            column("a", ValueType::Position2D, position()),
            column("b", ValueType::Position2D, position()),
        ],
        vec![],
    )
    .unwrap();
    let positions = table(vec![column("a", ValueType::Position2D, position())], vec![]).unwrap();
    assert!(!two_positions.is_subtype_of(&positions));
}

#[test]
fn a_nested_bundle_matches_by_its_members() {
    let vertices = |columns| table(columns, vec![]).unwrap();
    let mesh = |vertex_columns| {
        SlotType::bundle(
            Bundle::new(
                vec![member("vertices", vertices(vertex_columns), None)],
                false,
            )
            .unwrap(),
        )
    };
    let full = mesh(vec![
        column("position", ValueType::Position3D, position()),
        column("uv", ValueType::Vector2, None),
    ]);
    let wanted = mesh(vec![column("position", ValueType::Position3D, position())]);
    assert!(full.is_subtype_of(&wanted));
    assert!(!wanted.is_subtype_of(&full));
}

/// Columns of one length are a promise a Bundle of loose buffers does not
/// make: it plugs into no Table, though a Table plugs into it.
#[test]
fn a_bundle_sharing_an_extent_takes_only_one_sharing_it() {
    let columns = || vec![column("a", ValueType::Number, None)];
    let shared = table(columns(), vec![]).unwrap();
    let loose = SlotType::bundle(Bundle::new(columns(), false).unwrap());
    assert!(!loose.is_subtype_of(&shared));
    assert!(shared.is_subtype_of(&loose));
    assert_eq!(loose.matched_indices(&shared), None);
    assert_eq!(shared.matched_indices(&loose), Some(vec![0]));
}

/// A member's leaves start past those of the members before it, a nested
/// Bundle counting all of its own.
#[test]
fn the_leaves_of_a_member_follow_those_before_it() {
    let pair =
        SlotType::bundle(Bundle::new(vec![image_member("x"), image_member("y")], false).unwrap());
    let bundle = Bundle::new(
        vec![member("pair", pair, None), image_member("after")],
        false,
    )
    .unwrap();
    assert_eq!(bundle.leaf_range(&SlotId::new("pair").unwrap()), Some(0..2));
    assert_eq!(
        bundle.leaf_range(&SlotId::new("after").unwrap()),
        Some(2..3)
    );
    assert_eq!(bundle.leaf_range(&SlotId::new("missing").unwrap()), None);
}

impl SlotType {
    /// What [`SlotType::matched_leaves`] matches, by index.
    fn matched_indices(&self, wanted: &SlotType) -> Option<Vec<usize>> {
        self.matched_leaves(wanted)
            .map(|leaves| leaves.iter().map(|leaf| leaf.produced_index).collect())
    }
}

fn image_member(id: &str) -> Member {
    member(id, SlotType::RADIANCE_OF_A_POSITION_2D, None)
}

fn ids(path: &MemberPath) -> Vec<&str> {
    path.ids().iter().map(SlotId::as_str).collect()
}

/// A nested Bundle flattens depth first, each part named by its path.
#[test]
fn a_nested_bundle_flattens_by_member_path() {
    let vertices = SlotType::bundle(
        Bundle::new(vec![image_member("position"), depth_member("depth")], false).unwrap(),
    );
    let mesh = SlotType::bundle(
        Bundle::new(
            vec![member("vertices", vertices, None), image_member("albedo")],
            false,
        )
        .unwrap(),
    );
    let leaves = mesh.leaves();
    let paths: Vec<Vec<&str>> = leaves.iter().map(|(path, _)| ids(path)).collect();
    assert_eq!(
        paths,
        [
            vec!["vertices", "position"],
            vec!["vertices", "depth"],
            vec!["albedo"]
        ]
    );
    assert_eq!(mesh.leaf_count(), 3);
    assert_eq!(leaves[0].0.to_string(), "vertices.position");
    assert!(SlotType::RADIANCE_OF_A_POSITION_2D.leaves()[0].0.is_root());
}

/// Each leaf asked for is found in the producer, in the order asked,
/// whatever the producer's order; an extra member is skipped.
#[test]
fn the_leaves_matched_in_a_bigger_bundle_are_found_by_member() {
    let produced = SlotType::bundle(
        Bundle::new(
            vec![image_member("a"), image_member("extra"), image_member("b")],
            false,
        )
        .unwrap(),
    );
    let wanted =
        SlotType::bundle(Bundle::new(vec![image_member("b"), image_member("a")], false).unwrap());
    assert_eq!(produced.matched_indices(&wanted), Some(vec![2, 0]));
    assert_eq!(wanted.matched_indices(&produced), None);
    assert_eq!(
        produced.matched_indices(&SlotType::RADIANCE_OF_A_POSITION_2D),
        None
    );
}

#[test]
fn a_part_of_an_optional_bundle_is_optional() {
    let bundle = SlotType::bundle(Bundle::new(vec![image_member("a")], false).unwrap());
    assert!(bundle.clone().optional().leaves()[0].1.wrappers().optional);
    assert!(!bundle.leaves()[0].1.wrappers().optional);
}

#[test]
fn two_members_never_play_one_archetype_part() {
    let output = Some(Role::Archetype(ArchetypePart::GeneratorOutput));
    let twice = vec![
        member("a", SlotType::RADIANCE_OF_A_POSITION_2D, output.clone()),
        member("b", SlotType::RADIANCE_OF_A_POSITION_2D, output),
    ];
    assert!(Bundle::new(twice, false).is_err());
}

#[test]
fn members_sharing_an_extent_share_a_shape() {
    let image = member("image", SlotType::RADIANCE_OF_A_POSITION_2D, None);
    let buffer = column("buffer", ValueType::Number, None);
    assert!(Bundle::new(vec![image.clone(), buffer.clone()], true).is_err());
    assert!(Bundle::new(vec![image, buffer], false).is_ok());
    assert!(
        table(
            vec![member("image", SlotType::RADIANCE_OF_A_POSITION_2D, None)],
            vec![]
        )
        .is_err()
    );
}

#[test]
fn only_numeric_kinds_can_be_infinite() {
    assert!(single(ValueType::Integer).allowing_infinity().is_ok());
    assert!(single(ValueType::Duration).allowing_infinity().is_ok());
    assert!(single(ValueType::Text).allowing_infinity().is_err());
}

/// The subtype relations, transitive ones included.
#[test]
fn subtypes_follow_the_single_sensible_conversions() {
    let subtype = |value_type: ValueType, of: ValueType| value_type.is_subtype_of(&of);
    assert!(subtype(ValueType::Integer, ValueType::Number));
    assert!(subtype(ValueType::Number, ValueType::Color));
    assert!(subtype(ValueType::Color, ValueType::Radiance));
    assert!(subtype(ValueType::Number, ValueType::Radiance));
    assert!(subtype(ValueType::Percentage, ValueType::Color));
    assert!(subtype(ValueType::ImageSize, ValueType::Size2D));
    assert!(subtype(ValueType::ImageSize, ValueType::Vector2));
    assert!(subtype(ValueType::Position2D, ValueType::Vector2));
    assert!(subtype(ValueType::Text, ValueType::RichText));
    // Two readings, so a wire policy, never a subtype.
    assert!(!subtype(ValueType::Percentage, ValueType::Number));
    assert!(!subtype(ValueType::Radiance, ValueType::Color));
    assert!(!subtype(ValueType::Vector2, ValueType::Position2D));
    assert!(!subtype(ValueType::Number, ValueType::Integer));
}

#[test]
fn a_wrapper_can_be_added_by_a_subtype_but_never_dropped() {
    let number = single(ValueType::Number);
    let optional = number.clone().optional();
    let with_alpha = number.clone().with_alpha();
    let infinite = number.clone().allowing_infinity().unwrap();
    for wrapped in [optional, with_alpha, infinite] {
        assert!(number.is_subtype_of(&wrapped));
        assert!(!wrapped.is_subtype_of(&number));
    }
}

#[test]
fn a_single_value_is_a_constant_function_but_never_a_list() {
    let color = single(ValueType::Color);
    let image = LeafType::function_of_a_position_2d(ValueType::Color);
    let list = LeafType::list(ValueType::Color);
    assert!(color.is_subtype_of(&image));
    assert!(!image.is_subtype_of(&color));
    assert!(!color.is_subtype_of(&list));
    assert!(!list.is_subtype_of(&color));
    assert!(!list.is_subtype_of(&image));
    assert!(!image.is_subtype_of(&list));
}

fn function_of(parameters: &[ValueType], value_type: ValueType) -> LeafType {
    let parameters: Vec<Parameter> = parameters
        .iter()
        .enumerate()
        .map(|(index, value_type)| Parameter {
            id: format!("p{index}").into(),
            value_type: *value_type,
        })
        .collect();
    LeafType::new(
        value_type,
        Form::Function {
            parameters: Parameters::new(parameters).unwrap(),
        },
        Wrappers::NONE,
    )
    .unwrap()
}

/// Covariant in its output: a function giving `Color`s is one giving
/// `Radiance`, never the reverse.
#[test]
fn a_function_is_covariant_in_its_output() {
    let color = LeafType::function_of_a_position_2d(ValueType::Color);
    let radiance = LeafType::function_of_a_position_2d(ValueType::Radiance);
    assert!(color.is_subtype_of(&radiance));
    assert!(!radiance.is_subtype_of(&color));
}

/// Contravariant in its parameters: a function of a `Number` takes the
/// `Integer` a caller of a function of an `Integer` passes, never the
/// reverse.
#[test]
fn a_function_is_contravariant_in_its_parameters() {
    let of_number = function_of(&[ValueType::Number], ValueType::Color);
    let of_integer = function_of(&[ValueType::Integer], ValueType::Color);
    assert!(of_number.is_subtype_of(&of_integer));
    assert!(!of_integer.is_subtype_of(&of_number));
}

/// A function of a `Number` reads a percentage passed to it as is - 50% its 0.5 - though a
/// `Percentage` is no subtype of a `Number`: a Keyframes is called at a particle's age. Never the
/// reverse, which would make each a subtype of the other.
#[test]
fn a_function_of_a_number_takes_a_percentage_as_is() {
    let of_number = function_of(&[ValueType::Number], ValueType::Number);
    let of_percentage = function_of(&[ValueType::Percentage], ValueType::Number);
    let of_signed = function_of(&[ValueType::SignedPercentage], ValueType::Number);
    assert!(of_number.is_subtype_of(&of_percentage));
    assert!(of_number.is_subtype_of(&of_signed));
    assert!(!of_percentage.is_subtype_of(&of_number));
    let connects = |from: &LeafType, to: &LeafType| {
        SlotType::Leaf(from.clone()).connects_as_is(&SlotType::Leaf(to.clone()))
    };
    assert!(connects(&of_number, &of_percentage));
    assert!(!connects(&of_percentage, &of_number));
}

#[test]
fn a_function_of_another_arity_does_not_fit() {
    let of_one = function_of(&[ValueType::Color], ValueType::Color);
    let of_two = function_of(&[ValueType::Color, ValueType::Color], ValueType::Color);
    assert!(!of_one.is_subtype_of(&of_two));
    assert!(!of_two.is_subtype_of(&of_one));
}

#[test]
fn a_list_is_covariant_in_its_elements() {
    let percentages = LeafType::list(ValueType::Percentage);
    let colors = LeafType::list(ValueType::Color);
    assert!(percentages.is_subtype_of(&colors));
    assert!(!colors.is_subtype_of(&percentages));
}

#[test]
fn a_function_type_reads_as_arrows() {
    let image = SlotType::Leaf(LeafType::function_of_a_position_2d(ValueType::Color)).to_string();
    assert!(image.contains("Position 2D") && image.contains("->") && image.contains("Color"));
    let list = SlotType::column_of(ValueType::Number).to_string();
    assert!(list.contains("List") && list.contains("Number"));
}

#[test]
fn a_leaf_type_read_from_json_is_checked() {
    let image = serde_json::json!({
        "value_type": "Color",
        "parameters": [{"id": "position", "type": "Position2D"}],
        "with_alpha": true,
    });
    assert_eq!(
        serde_json::from_value::<LeafType>(image).unwrap(),
        LeafType::COLOR_OF_A_POSITION_2D
    );
    let infinite_text = serde_json::json!({"value_type": "Text", "maybe_infinite": true});
    assert!(serde_json::from_value::<LeafType>(infinite_text).is_err());
    let both = serde_json::json!({"value_type": "Color", "parameters": [], "list": true});
    assert!(serde_json::from_value::<LeafType>(both).is_err());
    let no_parameter = serde_json::json!({"value_type": "Color", "parameters": []});
    assert!(serde_json::from_value::<LeafType>(no_parameter).is_err());
    let bad_id = serde_json::json!({
        "value_type": "Color",
        "parameters": [{"id": "Not Snake", "type": "Position2D"}],
    });
    assert!(serde_json::from_value::<LeafType>(bad_id).is_err());
}

#[test]
fn a_leaf_type_writes_what_it_reads() {
    for leaf in [
        LeafType::COLOR_OF_A_POSITION_2D,
        LeafType::list(ValueType::Index),
        single(ValueType::Number).optional(),
    ] {
        let written = serde_json::to_value(&leaf).unwrap();
        assert_eq!(serde_json::from_value::<LeafType>(written).unwrap(), leaf);
    }
}

/// What it writes, it parses back, members and all; a path naming an id
/// against the convention does not parse.
#[test]
fn a_slot_path_parses_what_it_writes() {
    let path = SlotPath::of_slot(SlotId::new("transform").unwrap())
        .then(&SlotId::new("position").unwrap())
        .then(&SlotId::new("x").unwrap());
    assert_eq!(SlotPath::parse(&path.to_string()).unwrap(), path);
    assert_eq!(path.parent().unwrap().parent().unwrap().parent(), None);
    assert!(SlotPath::parse("transform..x").is_err());
    assert!(SlotPath::parse("").is_err());
}

/// A member of an optional Bundle is optional, however deep.
#[test]
fn a_member_type_is_optional_within_an_optional_bundle() {
    let inner = SlotType::bundle(Bundle::new(vec![depth_member("depth")], false).unwrap());
    let outer = SlotType::bundle(Bundle::new(vec![member("inner", inner, None)], false).unwrap())
        .optional();
    let inner_id = SlotId::new("inner").unwrap();
    let path = MemberPath::root()
        .then(&inner_id)
        .then(&SlotId::new("depth").unwrap());
    assert_eq!(
        outer.member_type(&path),
        Some(SlotType::single(ValueType::Depth).optional())
    );
    let missing = MemberPath::root().then(&SlotId::new("nope").unwrap());
    assert_eq!(outer.member_type(&missing), None);
}

#[test]
fn a_kind_counts_its_numbers() {
    assert_eq!(ValueType::Number.component_count(), Some(1));
    assert_eq!(ValueType::Duration.component_count(), Some(1));
    assert_eq!(ValueType::Position2D.component_count(), Some(2));
    assert_eq!(ValueType::Direction3D.component_count(), Some(3));
    assert_eq!(ValueType::Text.component_count(), None);
}

/// A name guesses a role only for a member that can play it: a word named `color` is no colour.
#[test]
fn a_name_guesses_a_role_only_a_member_of_its_type_can_play() {
    let guessed =
        |name: &str, value_type| Member::role_named_by(&SlotId::new(name).unwrap(), value_type);
    assert_eq!(guessed("color", ValueType::Text), None);
    assert_eq!(
        guessed("color", ValueType::Color),
        Some(Role::Element(ElementRole::Color))
    );
    assert_eq!(guessed("position", ValueType::Number), None);
    assert_eq!(
        guessed("pos", ValueType::Vector3),
        Some(Role::Element(ElementRole::Position))
    );
}
