//! What an unwired function input, or role input, places, by its type: the tables of the
//! functions a type defaults to, which an input declaring none of its own takes
//! (`slots::InputSlot::default_function`). Placing an entry copies the library entry its
//! default names into the project, and the entry's copy stores the copy it resolves to, which
//! its scene places (`scene_format::Scene::default_function`). See `309-Default Functions.md`.

use slots::{
    Carrier, EntryId, Form, InputSlot, Interface, LeafType, LibraryEntryId, PlugEnd, PlugInto,
    SlotPath, ValueType,
};
use utils::{Result, ResultExt};

/// The functions each type defaults to: the type of its parameter, the type it computes, and
/// the function, an entry of the package `coollab`.
// TODO(Functions) the designed test card in place of the Checkerboard, once the shipped library
// has it.
const DEFAULT_FUNCTIONS: [(ValueType, ValueType, &str); 2] = [
    (ValueType::Position2D, ValueType::SignedDistance, "Disk"),
    (ValueType::Position2D, ValueType::Color, "Checkerboard"),
];

/// What an unwired role input of a single value places, by its ValueType: the function lifted
/// into it (a shape outlined), or read by the domain rule (an image's point turned), an entry of
/// the package `coollab`. A ValueType missing from it, a `Number`, keeps its value's widget.
// TODO(Functions) the designed test card in place of the Checkerboard, once the shipped library
// has it.
const ROLE_DEFAULT_FUNCTIONS: [(ValueType, &str); 3] = [
    (ValueType::SignedDistance, "Disk"),
    (ValueType::Color, "Checkerboard"),
    (ValueType::Position2D, "Checkerboard"),
];

/// The function an unwired input of `leaf` places when it declares none; `None` for a single
/// value, and a type no function stands in for.
pub fn type_default_function(leaf: &LeafType) -> Result<Option<LibraryEntryId>> {
    let computed = leaf.value_type();
    let Some((_, _, id)) = (DEFAULT_FUNCTIONS.iter())
        .find(|(parameter, of, _)| of == computed && leaf.form().is_function_of(*parameter))
    else {
        return Ok(None);
    };
    coollab_entry(id).map(Some)
}

/// The function an unwired role input of `leaf` places when it declares none: a function
/// input's type's ([`type_default_function`]), a single value's by its ValueType
/// ([`ROLE_DEFAULT_FUNCTIONS`]); `None` for a ValueType no function stands in for.
pub fn role_default_function(leaf: &LeafType) -> Result<Option<LibraryEntryId>> {
    if *leaf.form() != Form::Value {
        return type_default_function(leaf);
    }
    let Some((_, id)) =
        (ROLE_DEFAULT_FUNCTIONS.iter()).find(|(value_type, _)| value_type == leaf.value_type())
    else {
        return Ok(None);
    };
    coollab_entry(id).map(Some)
}

/// Whether the input `slot`, nothing wired into it, places a function, which a UiNode may pick
/// in place of its default: an input of a function read by code, or a role input of a single
/// value with a default function (an Outline's shape). A role input whose ValueType no function
/// stands in for (a Sine's `x`) keeps its value.
pub fn places_a_function(slot: &InputSlot) -> bool {
    let Some(leaf) = slot.contract.leaf() else {
        return false;
    };
    if leaf.carrier != Carrier::Code {
        return false;
    }
    match leaf.slot_type.form() {
        Form::Value => slot.default_function.is_some() && slot.contract.plays_an_input_part(),
        Form::Function { .. } => true,
        Form::List => false,
    }
}

/// Whether a scene of `candidate` may be placed into the input `input` of a scene of `holder`
/// while nothing is wired into it ([`places_a_function`]): its one output, computed by code,
/// plugs into it as it is, lifted or by the domain rule, converting nothing - what an input
/// places is wired straight in.
pub fn fits_in_place_of_default(
    candidate: &Interface,
    holder: &Interface,
    input: &InputSlot,
) -> bool {
    let [output] = candidate.outputs.as_slice() else {
        return false;
    };
    if (output.contract.leaf()).is_none_or(|leaf| leaf.carrier != Carrier::Code) {
        return false;
    }
    let output_type = output.contract.slot_type();
    let from = PlugEnd::of_output(&output_type, Some(&output.contract));
    let path = SlotPath::of_slot(input.contract.id.clone());
    match holder.plug_into(&path, &input.label(), from, |_| None) {
        PlugInto::Allowed(offer) => {
            offer.value_type_step().is_none()
                && offer.alpha_removal().is_none()
                && offer.fit_domain().is_none()
        }
        PlugInto::RowsRead | PlugInto::Refused { .. } => false,
    }
}

fn coollab_entry(id: &str) -> Result<LibraryEntryId> {
    let id = EntryId::new(id).internal_context("a default function of the table")?;
    Ok(LibraryEntryId::coollab(id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::{Parameter, Parameters};

    fn function_of(parameter: ValueType, computed: ValueType) -> LeafType {
        let parameters = Parameters::new(vec![Parameter {
            id: "x".into(),
            value_type: parameter,
        }])
        .unwrap();
        LeafType::of(computed, Form::Function { parameters })
    }

    #[test]
    fn a_shape_defaults_to_a_disk_and_a_single_value_to_nothing() {
        let shape = LeafType::of(ValueType::SignedDistance, Form::IMAGE);
        let default = type_default_function(&shape)
            .unwrap()
            .map(|id| id.to_string());
        assert_eq!(default.as_deref(), Some("coollab::Disk"));
        let distance = LeafType::single(ValueType::SignedDistance);
        assert_eq!(type_default_function(&distance).unwrap(), None);
        let curve = function_of(ValueType::Number, ValueType::SignedDistance);
        assert_eq!(type_default_function(&curve).unwrap(), None);
    }

    /// A shape outlined while nothing is wired is a disk's outline; a number keeps its widget.
    #[test]
    fn a_role_input_of_a_single_value_defaults_by_its_value_type() {
        let default_of = |leaf: LeafType| {
            role_default_function(&leaf)
                .unwrap()
                .map(|id| id.to_string())
        };
        let distance = LeafType::single(ValueType::SignedDistance);
        assert_eq!(default_of(distance).as_deref(), Some("coollab::Disk"));
        let shape = LeafType::of(ValueType::SignedDistance, Form::IMAGE);
        assert_eq!(default_of(shape).as_deref(), Some("coollab::Disk"));
        assert_eq!(default_of(LeafType::single(ValueType::Number)), None);
    }

    /// The interface of the Brick whose json5 block is `declaration` and WGSL `main` is `code`.
    fn brick(declaration: &str, code: &str) -> Interface {
        let text = format!("```json5\n{declaration}\n```\n\n```wgsl\n{code}\n```\n");
        crate::read_brick(&text, &compiler::SharedModuleResolver::none())
            .unwrap()
            .interface()
    }

    fn disk() -> Interface {
        brick(
            r#"{outputs: [{id: "main", type: {parameters: [{id: "p", type: "Position2D"}], returns: "SignedDistance"}}]}"#,
            "fn main(p: vec2f) -> f32 { return length(p) - 0.5; }",
        )
    }

    fn checkerboard() -> Interface {
        brick(
            r#"{outputs: [{id: "main", type: {parameters: [{id: "p", type: "Position2D"}], returns: {type: "Color", space: "LinearSrgb", alpha: "Premultiplied"}}}]}"#,
            "fn main(p: vec2f) -> vec4f { return vec4f(p, 0.0, 1.0); }",
        )
    }

    fn outline() -> Interface {
        brick(
            r#"{
                inputs: [
                    {id: "shape", type: "SignedDistance", role: "modifier.input"},
                    {id: "thickness", type: "Length", default: 0.05},
                ],
                outputs: [{id: "main", type: "SignedDistance", role: "modifier.output"}],
            }"#,
            "fn main() -> f32 { return abs(shape()) - thickness(); }",
        )
    }

    fn rotate() -> Interface {
        brick(
            r#"{
                inputs: [{id: "point", type: "Position2D", role: "modifier.input"}],
                outputs: [{id: "main", type: "Position2D", role: "modifier.output"}],
            }"#,
            "fn main() -> vec2f { return point().yx; }",
        )
    }

    fn sine() -> Interface {
        brick(
            r#"{
                inputs: [{id: "x", type: "Number", default: 0, role: "modifier.input"}],
                outputs: [{id: "main", type: "Number", role: "modifier.output"}],
            }"#,
            "fn main() -> f32 { return sin(x()); }",
        )
    }

    fn input<'a>(interface: &'a Interface, id: &str) -> &'a InputSlot {
        interface.input(id).unwrap()
    }

    /// A role input with a default function places one, which a UiNode may pick another for; a
    /// role number keeps its value, and so does an input playing no role.
    #[test]
    fn a_role_input_with_a_default_function_places_a_function() {
        let outline = outline();
        assert!(places_a_function(input(&outline, "shape")));
        assert!(!places_a_function(input(&outline, "thickness")));
        assert!(!places_a_function(input(&sine(), "x")));
    }

    /// A shape fits a shape's place lifted, an image a point's by the domain rule; a number does
    /// not fit a shape's place, which it would plug into only converted.
    #[test]
    fn a_function_fits_a_role_input_lifted_or_by_the_domain_rule() {
        let (outline, rotate) = (outline(), rotate());
        let shape = input(&outline, "shape");
        assert!(fits_in_place_of_default(&disk(), &outline, shape));
        assert!(!fits_in_place_of_default(&checkerboard(), &outline, shape));
        assert!(!fits_in_place_of_default(&sine(), &outline, shape));
        let point = input(&rotate, "point");
        assert!(fits_in_place_of_default(&checkerboard(), &rotate, point));
        assert!(fits_in_place_of_default(&disk(), &rotate, point));
    }
}
