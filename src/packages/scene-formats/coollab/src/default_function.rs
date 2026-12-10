//! What an unwired function input, or picker, places, by its type: the tables of the
//! functions a type defaults to, which an input declaring none of its own takes
//! (`slots::InputSlot::default_function`). Placing an entry copies the library entry its
//! default names into the project, and the entry's copy stores the copy it resolves to, which
//! its scene places (`scene_format::Scene::default_function`). See `309-Default Functions.md`.

use scene_format::{SceneId, Scenes};
use slots::{
    Arriving, Carrier, DefaultFunction, Dimension, EntryId, Form, InputSlot, Interface, LeafType,
    LibraryEntryId, PlugEnd, PlugInto, ReadAs, SlotId, SlotPath, UsersWires, ValueType, Widget,
};
use std::collections::BTreeMap;
use utils::{Result, ResultExt};

/// The functions each type defaults to: the type of its parameter, the type it computes, and
/// the function, an entry of the package `coollab`.
// TODO(Functions) the designed test card in place of the Checkerboard, once the shipped library
// has it.
const DEFAULT_FUNCTIONS: [(ValueType, ValueType, &str); 5] = [
    (ValueType::Position2D, ValueType::SignedDistance, "Disk"),
    (ValueType::Position2D, ValueType::Color, "Checkerboard"),
    (ValueType::Position2D, ValueType::Percentage, "Checkerboard"),
    (ValueType::Number, ValueType::Number, "Sine"),
    (ValueType::Number, ValueType::Color, "Color Ramp"),
];

/// What an unwired picker of a single value declaring no default places, by its ValueType: the
/// function lifted into it (a shape outlined), or read by the domain rule (an image's point
/// turned), an entry of the package `coollab`. The one table an input playing what an effect
/// works on reads to be a picker (`slots::DeclaredInput::widget`): a ValueType missing from it, a
/// `Number`, keeps its value's widget, as does an input writing `widget: "value"` (Mix Colors' two
/// colours).
// TODO(Functions) the designed test card in place of the Checkerboard, once the shipped library
// has it.
// TODO(3D) stand-ins for the 3D subjects (a Position3D, a 3D signed distance), which keep a value
// widget until the 3D plan picks them.
const STAND_IN_FUNCTIONS: [(ValueType, &str); 4] = [
    (ValueType::SignedDistance, "Disk"),
    (ValueType::Color, "Checkerboard"),
    (ValueType::Percentage, "Checkerboard"),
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

/// The function an unwired picker of `leaf` places when it declares none: a function
/// input's type's ([`type_default_function`]), a single value's by its ValueType
/// ([`STAND_IN_FUNCTIONS`]); `None` for a ValueType no function stands in for.
pub fn stand_in_function(leaf: &LeafType) -> Result<Option<LibraryEntryId>> {
    if *leaf.form() != Form::Value {
        return type_default_function(leaf);
    }
    let Some((_, id)) =
        (STAND_IN_FUNCTIONS.iter()).find(|(value_type, _)| value_type == leaf.value_type())
    else {
        return Ok(None);
    };
    coollab_entry(id).map(Some)
}

/// `interface`, each input placing a function ([`places_a_function`]) and declaring none taking
/// its type's ([`stand_in_function`]): the one rule every format's interface goes through, so an
/// ISF's image input places the Checkerboard as a Brick's does.
pub fn with_type_default_functions(mut interface: Interface) -> Result<Interface> {
    for slot in &mut interface.inputs {
        if slot.default_function.is_some() || !places_a_function(slot) {
            continue;
        }
        let Some(leaf) = slot.contract.leaf() else {
            continue;
        };
        slot.default_function = stand_in_function(&leaf.slot_type)?.map(DefaultFunction::of_entry);
    }
    Ok(interface)
}

/// Whether the input `slot`, nothing wired into it, places a function, which a UiNode may pick
/// in place of its default: an input of a function read by code, or a picker of a single value,
/// whose function its code lifts, or reads by the domain rule (an Outline's shape). A value
/// widget (a Sine's `x`) keeps its value.
pub fn places_a_function(slot: &InputSlot) -> bool {
    is_value_picker(slot) || matches!(form_read_by_code(slot), Some(Form::Function { .. }))
}

/// Whether the input `slot` is a picker of a single value read by code: the function it places
/// lifted into it, or read by the domain rule. Its widget decides it, which a function input's
/// is always a picker.
fn is_value_picker(slot: &InputSlot) -> bool {
    form_read_by_code(slot) == Some(&Form::Value) && slot.widget == Widget::Function
}

/// Whether the input `slot`, nothing wired into it, has no function to read: a function read by
/// code declaring no default function, unless an image, which reads transparent where no function
/// stands in for its type (a `Radiance` image's). Its scene does not compile until one is wired (a
/// function of a number computing a shape).
pub fn has_no_function_unwired(slot: &InputSlot) -> bool {
    slot.default_function.is_none()
        && matches!(form_read_by_code(slot), Some(Form::Function { .. }))
        && (slot.contract.leaf()).is_some_and(|leaf| !leaf.slot_type.is_image_function())
}

/// The form of what `slot`'s code reads; `None` for an input of data.
fn form_read_by_code(slot: &InputSlot) -> Option<&Form> {
    let leaf = slot.contract.leaf()?;
    (leaf.carrier() == Carrier::Code).then(|| leaf.slot_type.form())
}

/// Where the functions pickers place while nothing is wired into them are found, and their
/// interfaces: the project's scenes, which a compile places, or the library, for an entry the
/// project holds no copy of yet.
pub trait DefaultFunctions {
    type Id: Clone + PartialEq;

    /// The interface of the function `id`; an error where it is missing or does not load.
    fn interface_of(&self, id: &Self::Id) -> Result<&Interface>;

    /// The function the input `input` of `holder` places while nothing is wired into it nor
    /// picked for it.
    fn default_of(&self, holder: &Self::Id, input: &InputSlot) -> Option<Self::Id>;
}

impl DefaultFunctions for Scenes {
    type Id = SceneId;

    fn interface_of(&self, id: &SceneId) -> Result<&Interface> {
        Ok(self.get(*id)?.interface().ready_or_error()?)
    }

    fn default_of(&self, holder: &SceneId, input: &InputSlot) -> Option<SceneId> {
        self.get(*holder).ok()?.default_function(&input.contract.id)
    }
}

/// What arrives into each picker of a single value of `holder` from the function it places
/// while nothing is wired into it, by input: what its placement lifts, or reads by the domain
/// rule - its default, itself placed with its own defaults ([`placed_output`]). Where no graph is
/// lowered: the compile places the functions themselves. `placing` are the defaults being placed,
/// the outermost first: one placing itself is left out, for the compile to refuse. An error
/// where `holder` or a default is missing or does not load.
pub fn picker_defaults_arriving<D: DefaultFunctions>(
    defaults: &D,
    holder: &D::Id,
    placing: &mut Vec<D::Id>,
) -> Result<BTreeMap<SlotId, Arriving>> {
    let interface = defaults.interface_of(holder)?;
    let mut arriving = BTreeMap::new();
    for slot in (interface.inputs.iter()).filter(|slot| is_value_picker(slot)) {
        let id = &slot.contract.id;
        let Some(default) = defaults.default_of(holder, slot) else {
            continue;
        };
        if placing.contains(&default) {
            continue;
        }
        placing.push(default.clone());
        let output = placed_output(defaults, &default, placing);
        placing.pop();
        if let Some(output) = output? {
            arriving.insert(id.clone(), output);
        }
    }
    Ok(arriving)
}

/// What the first output of the function `id` placed with nothing wired into it gives, each of
/// its pickers placing its default ([`picker_defaults_arriving`]); `None` where it has no
/// output. `placing` as [`picker_defaults_arriving`] takes it.
pub fn placed_output<D: DefaultFunctions>(
    defaults: &D,
    id: &D::Id,
    placing: &mut Vec<D::Id>,
) -> Result<Option<Arriving>> {
    let its_defaults = picker_defaults_arriving(defaults, id, placing)?;
    let interface = defaults.interface_of(id)?;
    let placement = interface.placement(None, |input| its_defaults.get(input).cloned())?;
    let (Some(output), Some(slot_type)) = (
        interface.outputs.first(),
        placement.output_types.into_iter().next(),
    ) else {
        return Ok(None);
    };
    Ok(Some(Arriving {
        slot_type,
        encoding: interface.arriving_encoding(&output.contract, &placement.bound_types)?,
    }))
}

/// Whether the function `candidate` may be placed into the input `input` of a scene of `holder`,
/// placed in `dimension`, while nothing is wired into it ([`places_a_function`]): its one output,
/// computed by code - passed as a function of its inputs where `input` reads it so
/// (`slots::Interface::read_as_function_by`), else placed with its own defaults
/// ([`placed_output`]: an Outline outlining a Disk is a shape) - plugs into it as it is, lifted
/// or by the domain rule, converting nothing: what an input places is wired straight in.
pub fn fits_in_place_of_default<D: DefaultFunctions>(
    defaults: &D,
    candidate: &D::Id,
    holder: &Interface,
    input: &InputSlot,
    dimension: Dimension,
) -> bool {
    let Ok(interface) = defaults.interface_of(candidate) else {
        return false;
    };
    let [output] = interface.outputs.as_slice() else {
        return false;
    };
    if output.contract.carrier() != Some(Carrier::Code) {
        return false;
    }
    // Nothing wired into it yet: no wire of the user's blocks passing it.
    let read = interface.read_as_function_by(&input.contract, dimension, &UsersWires::default());
    let Ok(read) = read else {
        return false;
    };
    let path = SlotPath::of_slot(input.contract.id.clone());
    let plugs_as_it_is = |from: PlugEnd| match holder.plug_into(
        &path,
        &input.label(dimension),
        from,
        None,
        |_| None,
    ) {
        PlugInto::Allowed(offer) => offer.converts_nothing(),
        PlugInto::Refused { .. } => false,
    };
    match read {
        ReadAs::Function(function) => plugs_as_it_is(function.plug_end()),
        ReadAs::Blocked(_) => false,
        ReadAs::Value => {
            let Ok(Some(placed)) = placed_output(defaults, candidate, &mut Vec::new()) else {
                return false;
            };
            plugs_as_it_is(PlugEnd::of_output(
                &placed.slot_type,
                Some(&output.contract),
            ))
        }
    }
}

fn coollab_entry(id: &str) -> Result<LibraryEntryId> {
    let id = EntryId::new(id).internal_context("a default function of the table")?;
    Ok(LibraryEntryId::coollab(id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::read_brick;
    use compiler::SharedModuleResolver;
    use utils::OptionExt;

    #[test]
    fn each_type_defaults_to_its_function_and_a_single_value_to_nothing() {
        let shape = LeafType::of(ValueType::SignedDistance, Form::FUNCTION_OF_A_POSITION_2D);
        let default = type_default_function(&shape)
            .unwrap()
            .map(|id| id.to_string());
        assert_eq!(default.as_deref(), Some("coollab::Disk"));
        for image in [ValueType::Color, ValueType::Percentage] {
            let image = LeafType::of(image, Form::FUNCTION_OF_A_POSITION_2D);
            let default = type_default_function(&image)
                .unwrap()
                .map(|id| id.to_string());
            assert_eq!(default.as_deref(), Some("coollab::Checkerboard"));
        }
        let distance = LeafType::single(ValueType::SignedDistance);
        assert_eq!(type_default_function(&distance).unwrap(), None);
        let curve = LeafType::of(ValueType::SignedDistance, Form::FUNCTION_OF_A_NUMBER);
        assert_eq!(type_default_function(&curve).unwrap(), None);
        let curve = LeafType::of(ValueType::Number, Form::FUNCTION_OF_A_NUMBER);
        let default = type_default_function(&curve)
            .unwrap()
            .map(|id| id.to_string());
        assert_eq!(default.as_deref(), Some("coollab::Sine"));
        let colours = LeafType::of(ValueType::Color, Form::FUNCTION_OF_A_NUMBER);
        let default = type_default_function(&colours)
            .unwrap()
            .map(|id| id.to_string());
        assert_eq!(default.as_deref(), Some("coollab::Color Ramp"));
    }

    /// An image read by code places the Checkerboard whatever format declares it, as an ISF's does;
    /// a default declared is kept, and an image read as data places nothing.
    #[test]
    fn every_format_s_function_input_takes_its_type_s_default() {
        use slots::prelude::ColorValue;
        use slots::{AcceptedEncodings, InputSlotContract, SlotId};
        let image = |id: &str| {
            InputSlot::new(InputSlotContract::read_by_code(
                SlotId::new(id).unwrap(),
                LeafType::IMAGE,
                ColorValue::ENCODING,
            ))
        };
        let declared = InputSlot {
            default_function: Some(DefaultFunction::of_entry(coollab_entry("Disk").unwrap())),
            ..image("declared")
        };
        let data = InputSlot::new(InputSlotContract::new(
            SlotId::new("data").unwrap(),
            LeafType::IMAGE,
            AcceptedEncodings::only(ColorValue::ENCODING),
        ));
        let interface = Interface {
            inputs: vec![image("image"), declared, data],
            outputs: Vec::new(),
        };
        let interface = with_type_default_functions(interface).unwrap();
        let default_of = |id: &str| interface.input(id).unwrap().default_entry().cloned();
        let default_of = |id: &str| default_of(id).map(|entry| entry.to_string());
        assert_eq!(
            default_of("image").as_deref(),
            Some("coollab::Checkerboard")
        );
        assert_eq!(default_of("declared").as_deref(), Some("coollab::Disk"));
        assert_eq!(default_of("data"), None);
    }

    /// A shape outlined while nothing is wired is a disk's outline; a number keeps its widget.
    #[test]
    fn a_role_input_of_a_single_value_defaults_by_its_value_type() {
        let default_of =
            |leaf: LeafType| stand_in_function(&leaf).unwrap().map(|id| id.to_string());
        let distance = LeafType::single(ValueType::SignedDistance);
        assert_eq!(default_of(distance).as_deref(), Some("coollab::Disk"));
        let shape = LeafType::of(ValueType::SignedDistance, Form::FUNCTION_OF_A_POSITION_2D);
        assert_eq!(default_of(shape).as_deref(), Some("coollab::Disk"));
        assert_eq!(default_of(LeafType::single(ValueType::Number)), None);
    }

    /// The interface of the Brick whose json5 block is `declaration` and WGSL `main` is `code`.
    fn brick(declaration: &str, code: &str) -> Interface {
        let text = format!("```json5\n{declaration}\n```\n\n```wgsl\n{code}\n```\n");
        read_brick(&text, &SharedModuleResolver::none())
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
            r#"{outputs: [{id: "main", type: {parameters: [{id: "p", type: "Position2D"}], returns: "Percentage"}}]}"#,
            "fn main(p: vec2f) -> f32 { return p.x; }",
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

    /// A picker places a function, which a UiNode may pick another for; a subject number keeps
    /// its value, and so does an input playing no role.
    #[test]
    fn a_picker_places_a_function() {
        let outline = outline();
        assert!(places_a_function(input(&outline, "shape")));
        assert!(!places_a_function(input(&outline, "thickness")));
        assert!(!places_a_function(input(&sine(), "x")));
    }

    /// A picker declaring no default places its type's default function; a value widget, though
    /// it plays a subject whose type one stands in for, keeps its value and is never a pick.
    #[test]
    fn a_picker_places_its_type_s_function_a_value_widget_never_does() {
        let mix = brick(
            r#"{
                inputs: [
                    {id: "a", type: "Color", space: "srgb", alpha: "Straight", default: {r: 0, g: 0, b: 0, a: 1}, role: "transition.from", widget: "value"},
                    {id: "b", type: "Color", space: "srgb", alpha: "Straight", role: "transition.to"},
                    {id: "t", type: "Percentage", default: 0.5, role: "transition.progress"},
                ],
                outputs: [{id: "main", type: "Color", space: "srgb", alpha: "Straight", role: "transition.output"}],
            }"#,
            "fn main() -> vec4f { return mix(a(), b(), t()); }",
        );
        assert!(!places_a_function(input(&mix, "a")));
        assert!(input(&mix, "a").fields(Dimension::Two).default.is_some());
        let picked = input(&mix, "b").default_entry().map(ToString::to_string);
        assert_eq!(picked.as_deref(), Some("coollab::Checkerboard"));
        assert!(!places_a_function(input(&mix, "t")));
        // A picker of a Number, which no function stands in for, names the one it places.
        let text = "```json5\n{inputs: [{id: \"x\", type: \"Number\", widget: \"function\"}], outputs: [{id: \"main\", type: \"Number\"}]}\n```\n\n```wgsl\nfn main() -> f32 { return x(); }\n```\n";
        assert!(read_brick(text, &SharedModuleResolver::none()).is_err());
    }

    /// A ring of copies of a shape: reads a function of a position.
    fn ring() -> Interface {
        brick(
            r#"{
                inputs: [{id: "shape", type: {parameters: [{id: "p", type: "Position2D"}], returns: "SignedDistance"}, bounds: {dilate: "0.5"}}],
                outputs: [{id: "main", type: {parameters: [{id: "p", type: "Position2D"}], returns: "SignedDistance"}}],
            }"#,
            "fn main(p: vec2f) -> f32 { return shape(p - vec2f(0.5, 0.0)); }",
        )
    }

    /// A function fits an input reading a function of the same parameters by position, whatever
    /// their ids: a Disk of its `p` where a shape of a `position` is read.
    #[test]
    fn a_function_fits_whatever_its_parameters_are_named() {
        let holder = brick(
            r#"{
                inputs: [{id: "shape", type: {parameters: [{id: "position", type: "Position2D"}], returns: "SignedDistance"}, bounds: {dilate: "0.5"}}],
                outputs: [{id: "main", type: {parameters: [{id: "p", type: "Position2D"}], returns: "SignedDistance"}}],
            }"#,
            "fn main(p: vec2f) -> f32 { return shape(p); }",
        );
        assert!(fits(
            &entries(),
            "coollab::Disk",
            &holder,
            input(&holder, "shape")
        ));
    }

    /// Entries by their library id, each picker's default the one its interface names.
    struct Entries(BTreeMap<String, Interface>);

    impl DefaultFunctions for Entries {
        type Id = String;

        fn interface_of(&self, id: &String) -> Result<&Interface> {
            self.0.get(id).internal_context("no such entry")
        }

        fn default_of(&self, _: &String, input: &InputSlot) -> Option<String> {
            input.default_entry().map(ToString::to_string)
        }
    }

    fn entries() -> Entries {
        Entries(BTreeMap::from([
            ("coollab::Disk".to_owned(), disk()),
            ("checkerboard".to_owned(), checkerboard()),
            ("outline".to_owned(), outline()),
            ("rotate".to_owned(), rotate()),
            ("sine".to_owned(), sine()),
        ]))
    }

    fn fits(entries: &Entries, candidate: &str, holder: &Interface, input: &InputSlot) -> bool {
        fits_in_place_of_default(
            entries,
            &candidate.to_owned(),
            holder,
            input,
            Dimension::Two,
        )
    }

    /// A shape fits a shape's place lifted, an image a point's by the domain rule; a number does
    /// not fit a shape's place, which it would plug into only converted.
    #[test]
    fn a_function_fits_a_role_input_lifted_or_by_the_domain_rule() {
        let (entries, outline, rotate) = (entries(), outline(), rotate());
        let shape = input(&outline, "shape");
        assert!(fits(&entries, "coollab::Disk", &outline, shape));
        assert!(!fits(&entries, "checkerboard", &outline, shape));
        assert!(!fits(&entries, "sine", &outline, shape));
        let point = input(&rotate, "point");
        assert!(fits(&entries, "checkerboard", &rotate, point));
        assert!(fits(&entries, "coollab::Disk", &rotate, point));
    }

    /// An Outline placed alone outlines its default Disk, lifted: a shape, a function of a
    /// position, which fits where one is read - though it declares a single distance. Without
    /// its default, it fits nowhere.
    #[test]
    fn a_candidate_is_judged_with_its_own_picker_defaults_placed() {
        let (mut entries, ring) = (entries(), ring());
        let shape = input(&ring, "shape");
        let placed = placed_output(&entries, &"outline".to_owned(), &mut Vec::new())
            .unwrap()
            .unwrap();
        let placed = placed.slot_type.as_leaf().unwrap();
        assert_eq!(*placed.value_type(), ValueType::SignedDistance);
        assert!(placed.form().is_function_of_a_position_2d(), "{placed:?}");
        assert!(fits(&entries, "outline", &ring, shape));
        entries.0.remove("coollab::Disk");
        assert!(!fits(&entries, "outline", &ring, shape));
    }
}
