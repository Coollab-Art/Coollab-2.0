//! What an unwired function input, or picker, places, by its role, then its type: the tables of
//! the functions a role and a type default to, which an input declaring none of its own takes
//! (`slots::InputSlot::default_function`). Placing an entry copies the library entry its
//! default names into the project, and the entry's copy stores the copy it resolves to, which
//! its scene places (`scene_format::Scene::default_function`). See `309-Default Functions.md`.

use scene_format::{SceneId, Scenes};
use slots::{
    ArchetypePart, Arriving, Carrier, DefaultFunction, Dimension, EntryId, Form, InputSlot,
    Interface, LeafType, LibraryEntryId, PlugEnd, PlugInto, ReadAs, Role, SlotId, SlotPath,
    UserWires, ValueType, Widget,
};
use std::collections::BTreeMap;
use utils::{Result, ResultExt};

/// The functions each type defaults to: the type of its parameter, the type it computes, and
/// the function, an entry of the package `coollab`. An image playing no part is no subject of its
/// scene (a mask, a flow), so it is Transparent; the images a scene works on take theirs from
/// [`ROLE_STAND_IN_FUNCTIONS`].
// TODO(Functions) the designed test card in place of the Checkerboard, once the shipped library
// has it (and its pair, `ROLE_STAND_IN_FUNCTIONS`).
const DEFAULT_FUNCTIONS: [(ValueType, ValueType, &str); 6] = [
    (ValueType::Position2D, ValueType::SignedDistance, "Disk"),
    (ValueType::Position2D, ValueType::Color, "Transparent"),
    (ValueType::Position2D, ValueType::Percentage, "Checkerboard"),
    (ValueType::Number, ValueType::Number, "Sine"),
    (ValueType::Number, ValueType::Color, "Color Ramp"),
    (ValueType::Percentage, ValueType::Position2D, "Circle"),
];

/// What an unwired picker of a single value declaring no default places, by its ValueType: the
/// function lifted into it (a shape outlined), or read by the domain rule (an image's point
/// turned), an entry of the package `coollab`. With [`ROLE_STAND_IN_FUNCTIONS`], the tables an
/// input playing what an effect works on reads to be a picker (`slots::DeclaredInput::widget`): a
/// ValueType missing from both, a `Number`, keeps its value's widget, as does an input writing
/// `widget: "value"` (Mix Colors' two colours).
// TODO(Functions) the designed test card in place of the Checkerboard, once the shipped library
// has it (and its pair, `ROLE_STAND_IN_FUNCTIONS`).
// TODO(3D) stand-ins for the 3D subjects (a Position3D, a 3D signed distance), which keep a value
// widget until the 3D plan picks them.
const STAND_IN_FUNCTIONS: [(ValueType, &str); 4] = [
    (ValueType::SignedDistance, "Disk"),
    (ValueType::Color, "Transparent"),
    (ValueType::Percentage, "Checkerboard"),
    (ValueType::Position2D, "Checkerboard"),
];

/// The images an input playing a part places, read before its type's ([`DEFAULT_FUNCTIONS`],
/// [`STAND_IN_FUNCTIONS`]): the part, the ValueType of the image, and the function, an entry of
/// the package `coollab`, a function of a `Position2D`. Each shows what its scene does with nothing
/// wired into it: an effect's subject is a Checkerboard, and a transition's and a blend's two
/// images differ.
// TODO(Functions) the designed test card and its pair in place of the Checkerboard and the Radial
// Gradient, once the shipped library has them.
const ROLE_STAND_IN_FUNCTIONS: [(ArchetypePart, ValueType, &str); 5] = [
    (
        ArchetypePart::ModifierInput,
        ValueType::Color,
        "Checkerboard",
    ),
    (
        ArchetypePart::TransitionFrom,
        ValueType::Color,
        "Checkerboard",
    ),
    (
        ArchetypePart::TransitionTo,
        ValueType::Color,
        "Radial Gradient",
    ),
    (ArchetypePart::BlendUnder, ValueType::Color, "Checkerboard"),
    (
        ArchetypePart::BlendOver,
        ValueType::Color,
        "Radial Gradient",
    ),
];

/// The function an unwired input of `leaf` places when it declares none, by its id in the package
/// `coollab` ([`DEFAULT_FUNCTIONS`]); `None` for a single value, and a type no function stands in
/// for.
fn type_default_name(leaf: &LeafType) -> Option<&'static str> {
    let computed = leaf.value_type();
    (DEFAULT_FUNCTIONS.iter())
        .find(|(parameter, of, _)| of == computed && leaf.form().is_function_of(*parameter))
        .map(|(_, _, id)| *id)
}

/// The function an unwired picker of `leaf`, playing `role`, places when it declares none: its
/// role's ([`ROLE_STAND_IN_FUNCTIONS`]), else a function input's type's ([`DEFAULT_FUNCTIONS`]),
/// a single value's by its ValueType ([`STAND_IN_FUNCTIONS`]); `None` for a ValueType no function
/// stands in for.
pub fn stand_in_function(role: Option<&Role>, leaf: &LeafType) -> Result<Option<LibraryEntryId>> {
    stand_in_name(role, leaf).map(coollab_entry).transpose()
}

/// [`stand_in_function`]'s entry, by its id in the package `coollab`.
fn stand_in_name(role: Option<&Role>, leaf: &LeafType) -> Option<&'static str> {
    role_stand_in_name(role, leaf).or_else(|| type_stand_in_name(leaf))
}

/// The image an input of `leaf` playing `role` places, read lifted where it is a single value
/// ([`ROLE_STAND_IN_FUNCTIONS`]); `None` for a role none stands in for.
fn role_stand_in_name(role: Option<&Role>, leaf: &LeafType) -> Option<&'static str> {
    let Some(Role::Archetype(played)) = role else {
        return None;
    };
    let is_an_image =
        *leaf.form() == Form::Value || leaf.form().is_function_of(ValueType::Position2D);
    if !is_an_image {
        return None;
    }
    (ROLE_STAND_IN_FUNCTIONS.iter())
        .find(|(part, value_type, _)| part == played && value_type == leaf.value_type())
        .map(|(_, _, id)| *id)
}

/// The function an unwired picker of `leaf` places by its type alone.
fn type_stand_in_name(leaf: &LeafType) -> Option<&'static str> {
    if *leaf.form() != Form::Value {
        return type_default_name(leaf);
    }
    (STAND_IN_FUNCTIONS.iter())
        .find(|(value_type, _)| value_type == leaf.value_type())
        .map(|(_, id)| *id)
}

/// `interface`, each input placing a function ([`places_a_function`]) and declaring none taking
/// the one standing in for its role and its type ([`slot_stand_in_function`]): the one rule every
/// format's interface goes through, so an ISF's image input places what a Brick's does, read by
/// code or through its texture: the Checkerboard for its effect's subject, Transparent for any
/// other, and an ISF transition's two images differ as a Brick's do.
pub fn with_stand_in_functions(mut interface: Interface) -> Result<Interface> {
    for slot in &mut interface.inputs {
        if slot.default_function.is_none() {
            slot.default_function = slot_stand_in_function(slot)?;
        }
    }
    Ok(interface)
}

/// The function standing in for the input `slot` while nothing is wired into it, by its role and
/// its type ([`stand_in_function`]); `None` for one placing no function ([`places_a_function`]),
/// and one following the dimension, a Brick's, which declares its own.
pub(crate) fn slot_stand_in_function(slot: &InputSlot) -> Result<Option<DefaultFunction>> {
    let Some(leaf) = slot.contract.leaf() else {
        return Ok(None);
    };
    if !places_a_function(slot, Dimension::default()) {
        return Ok(None);
    }
    let stand_in = stand_in_leaf(slot, &leaf.slot_type)?;
    Ok(stand_in_function(slot.contract.role.as_ref(), &stand_in)?.map(DefaultFunction::of_entry))
}

/// The leaf of `slot`, of type `leaf`, a function stands in for: a `Color` one for an input of
/// any colour (a graph's image Input, of `Radiance` until a placement binds it), which a
/// `Color` function binds.
fn stand_in_leaf(slot: &InputSlot, leaf: &LeafType) -> Result<LeafType> {
    let of_any_colour =
        (slot.contract.parameter()).is_some_and(|generic| generic.bound.admits(ValueType::Color));
    if !of_any_colour {
        return Ok(leaf.clone());
    }
    LeafType::new(ValueType::Color, leaf.form().clone(), leaf.wrappers())
}

/// Whether the input `slot`, placed in `dimension` with nothing wired into it, places a function,
/// which a UiNode may pick in place of its default: an input of a function read by code, or a
/// picker of a single value, whose function its code lifts, or reads by the domain rule (an
/// Outline's shape), or an image read as data, baked (an ISF's image read through its texture, a
/// graph's image Input). A value widget (a Sine's `x`) keeps its value.
pub fn places_a_function(slot: &InputSlot, dimension: Dimension) -> bool {
    is_value_picker(slot, dimension)
        || matches!(
            form_read_by_code(slot, dimension),
            Some(Form::Function { .. })
        )
        || is_image_read_as_data(slot, dimension)
}

/// Whether the input `slot`, placed in `dimension`, reads a function of a `Position2D` as data:
/// baked into an ImageData, which only a function of a `Position2D` is.
fn is_image_read_as_data(slot: &InputSlot, dimension: Dimension) -> bool {
    (slot.contract.leaf_in(dimension)).is_some_and(|leaf| {
        leaf.carrier() == Carrier::Data && leaf.slot_type.is_function_of_a_position_2d()
    })
}

/// Whether the input `slot`, placed in `dimension`, is a picker of a single value read by code: the
/// function it places lifted into it, or read by the domain rule. Its widget decides it, which a
/// function input's is always a picker.
fn is_value_picker(slot: &InputSlot, dimension: Dimension) -> bool {
    form_read_by_code(slot, dimension) == Some(&Form::Value) && slot.widget == Widget::Function
}

/// Whether the input `slot`, placed in `dimension` with nothing wired into it, has no function to
/// read: a function read by code placing no default function, unless an image, which reads
/// transparent where no function stands in for its type (a `Radiance` image no placement binds to
/// a colour), as an image read as data does. Its scene does not compile until one is wired (a
/// function of a number computing a shape).
pub fn has_no_function_unwired(slot: &InputSlot, dimension: Dimension) -> bool {
    slot.default_function.is_none()
        && matches!(
            form_read_by_code(slot, dimension),
            Some(Form::Function { .. })
        )
        && (slot.contract.leaf_in(dimension))
            .is_some_and(|leaf| !leaf.slot_type.is_image_function())
}

/// The form of what `slot`'s code reads, placed in `dimension`; `None` for an input of data, and
/// for one following the dimension where no function stands in for its leaf in `dimension`: the
/// function its reader places is the one standing in for its leaf in 2D.
// TODO(3D) stand-ins for the 3D subjects make a `Position` subject a picker in 3D too.
fn form_read_by_code(slot: &InputSlot, dimension: Dimension) -> Option<&Form> {
    let leaf = slot.contract.leaf_in(dimension)?;
    let follows_the_dimension = slot.contract.leaf().is_none();
    if follows_the_dimension
        && stand_in_name(slot.contract.role.as_ref(), &leaf.slot_type).is_none()
    {
        return None;
    }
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
    // Nothing wired binds no dimension: the functions standing in place it in 2D.
    let pickers =
        (interface.inputs.iter()).filter(|slot| is_value_picker(slot, Dimension::default()));
    for slot in pickers {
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
    let binding = interface.binding(None, |input| its_defaults.get(input).cloned())?;
    let (Some(output), Some(slot_type)) = (
        interface.outputs.first(),
        binding.output_types.into_iter().next(),
    ) else {
        return Ok(None);
    };
    Ok(Some(Arriving {
        slot_type,
        encoding: interface.arriving_encoding(&output.contract, &binding.bound_types)?,
        conversion: None,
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
    let read = interface.read_as_function_by(&input.contract, dimension, &UserWires::default());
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
        PlugInto::Bridged { .. } | PlugInto::Refused { .. } => false,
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
    use isf::IsfSource;
    use scene_format::SceneFormat;
    use slots::prelude::ColorValue;
    use slots::{AcceptedEncodings, InputSlotContract};
    use std::path::Path;
    use utils::OptionExt;

    #[test]
    fn each_type_defaults_to_its_function_and_a_single_value_to_nothing() {
        let default_of = |value_type, form| type_default_name(&LeafType::of(value_type, form));
        const OF_A_POSITION: Form = Form::FUNCTION_OF_A_POSITION_2D;
        assert_eq!(
            default_of(ValueType::SignedDistance, OF_A_POSITION),
            Some("Disk")
        );
        assert_eq!(
            default_of(ValueType::Color, OF_A_POSITION),
            Some("Transparent")
        );
        assert_eq!(
            default_of(ValueType::Percentage, OF_A_POSITION),
            Some("Checkerboard")
        );
        assert_eq!(default_of(ValueType::SignedDistance, Form::Value), None);
        const OF_A_NUMBER: Form = Form::FUNCTION_OF_A_NUMBER;
        assert_eq!(default_of(ValueType::SignedDistance, OF_A_NUMBER), None);
        assert_eq!(default_of(ValueType::Number, OF_A_NUMBER), Some("Sine"));
        assert_eq!(
            default_of(ValueType::Color, OF_A_NUMBER),
            Some("Color Ramp")
        );
        let of_a_percentage = Form::Function {
            parameters: slots::Parameters::new(vec![ValueType::Percentage]).unwrap(),
        };
        assert_eq!(
            default_of(ValueType::Position2D, of_a_percentage),
            Some("Circle")
        );
    }

    /// An image places the same function whatever format declares it, read by code or as data, as
    /// an ISF's does: the Checkerboard for an effect's subject, Transparent for any other; a
    /// default declared is kept, and a function of a number read as data, which no bake makes an
    /// ImageData of, places nothing.
    #[test]
    fn every_format_s_function_input_takes_its_type_s_default() {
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
        let ramp = InputSlot::new(InputSlotContract::new(
            SlotId::new("ramp").unwrap(),
            LeafType::of(ValueType::Color, Form::FUNCTION_OF_A_NUMBER),
            AcceptedEncodings::only(ColorValue::ENCODING),
        ));
        let mut subject = image("subject");
        subject.contract.role = Some(Role::Archetype(ArchetypePart::ModifierInput));
        let interface = Interface {
            inputs: vec![image("image"), subject, declared, data, ramp],
            outputs: Vec::new(),
        };
        let interface = with_stand_in_functions(interface).unwrap();
        let default_of = |id: &str| interface.input(id).unwrap().default_entry().cloned();
        let default_of = |id: &str| default_of(id).map(|entry| entry.to_string());
        assert_eq!(default_of("image").as_deref(), Some("coollab::Transparent"));
        assert_eq!(
            default_of("subject").as_deref(),
            Some("coollab::Checkerboard")
        );
        assert_eq!(default_of("declared").as_deref(), Some("coollab::Disk"));
        assert_eq!(default_of("data").as_deref(), Some("coollab::Transparent"));
        assert_eq!(default_of("ramp"), None);
    }

    /// A shape outlined while nothing is wired is a disk's outline; a number keeps its widget.
    #[test]
    fn a_role_input_of_a_single_value_defaults_by_its_value_type() {
        let default_of = |leaf: LeafType| {
            stand_in_function(None, &leaf)
                .unwrap()
                .map(|id| id.to_string())
        };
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
            r#"{outputs: [{id: "main", type: {parameters: ["Position2D"], returns: "SignedDistance"}, role: "generator.output"}]}"#,
            "fn main(p: vec2f) -> f32 { return length(p) - 0.5; }",
        )
    }

    fn checkerboard() -> Interface {
        brick(
            r#"{outputs: [{id: "main", type: {parameters: ["Position2D"], returns: "Percentage"}, role: "generator.output"}]}"#,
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
        assert!(places_a_function(input(&outline, "shape"), Dimension::Two));
        assert!(!places_a_function(
            input(&outline, "thickness"),
            Dimension::Two
        ));
        assert!(!places_a_function(input(&sine(), "x"), Dimension::Two));
    }

    /// A picker declaring no default places its role's default function; a value widget, though
    /// it plays a subject one stands in for, keeps its value and is never a pick.
    #[test]
    fn a_picker_places_its_role_s_function_a_value_widget_never_does() {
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
        assert!(!places_a_function(input(&mix, "a"), Dimension::Two));
        assert!(input(&mix, "a").fields(Dimension::Two).default.is_some());
        assert_eq!(input(&mix, "a").default_function, None);
        let picked = input(&mix, "b").default_entry().map(ToString::to_string);
        assert_eq!(picked.as_deref(), Some("coollab::Radial Gradient"));
        assert!(!places_a_function(input(&mix, "t"), Dimension::Two));
        // A picker of a Number, which no function stands in for, names the one it places.
        let text = "```json5\n{inputs: [{id: \"x\", type: \"Number\", widget: \"function\"}], outputs: [{id: \"main\", type: \"Number\", role: \"generator.output\"}]}\n```\n\n```wgsl\nfn main() -> f32 { return x(); }\n```\n";
        assert!(read_brick(text, &SharedModuleResolver::none()).is_err());
    }

    fn default_entry_of(interface: &Interface, id: &str) -> Option<String> {
        input(interface, id)
            .default_entry()
            .map(ToString::to_string)
    }

    /// A transition's two images, and a blend's, place two different functions while nothing is
    /// wired into them, so each shows what it does placed alone.
    #[test]
    fn a_transition_s_and_a_blend_s_two_images_place_two_different_functions() {
        let transition = brick(
            r#"{
                inputs: [
                    {id: "start", type: "Color", space: "srgb", alpha: "Straight", role: "transition.from"},
                    {id: "end", type: "Color", space: "srgb", alpha: "Straight", role: "transition.to"},
                    {id: "t", type: "Percentage", default: 0.5, role: "transition.progress"},
                ],
                outputs: [{id: "main", type: "Color", space: "srgb", alpha: "Straight", role: "transition.output"}],
            }"#,
            "fn main() -> vec4f { return mix(start(), end(), t()); }",
        );
        let from = default_entry_of(&transition, "start");
        let to = default_entry_of(&transition, "end");
        assert!(from.is_some() && to.is_some());
        assert_ne!(from, to);
        let blend = brick(
            r#"{
                inputs: [
                    {id: "over", type: "Color", space: "linear_srgb", alpha: "Premultiplied", role: "blend.over"},
                    {id: "under", type: "Color", space: "linear_srgb", alpha: "Premultiplied", role: "blend.under"},
                ],
                outputs: [{id: "main", type: "Color", space: "linear_srgb", alpha: "Premultiplied", role: "blend.output"}],
            }"#,
            "fn main() -> vec4f { return over() + under() * (1.0 - over().a); }",
        );
        let over = default_entry_of(&blend, "over");
        let under = default_entry_of(&blend, "under");
        assert!(over.is_some() && under.is_some());
        assert_ne!(over, under);
    }

    /// An ISF transition's two images, functions of a position, take the two functions a Brick
    /// transition's do: one rule for every format.
    #[test]
    fn an_isf_transition_s_two_images_place_two_different_functions() {
        let fragment = r#"/*{
            "ISFVSN": "2",
            "INPUTS": [
                {"NAME": "startImage", "TYPE": "image"},
                {"NAME": "endImage", "TYPE": "image"},
                {"NAME": "progress", "TYPE": "float", "DEFAULT": 0.5}
            ]
        }*/
        void main() {
            gl_FragColor = mix(IMG_NORM_PIXEL(startImage, isf_FragNormCoord), IMG_NORM_PIXEL(endImage, isf_FragNormCoord), progress);
        }"#;
        let isf = IsfSource::read_beside(Path::new("nowhere"), "Fade", fragment).unwrap();
        let (interface, _) = isf.interface().unwrap();
        let interface = with_stand_in_functions(interface).unwrap();
        let from = default_entry_of(&interface, "start_image");
        let to = default_entry_of(&interface, "end_image");
        assert_eq!(from.as_deref(), Some("coollab::Checkerboard"));
        assert_eq!(to.as_deref(), Some("coollab::Radial Gradient"));
    }

    /// A ring of copies of a shape: reads a function of a position.
    fn ring() -> Interface {
        brick(
            r#"{
                inputs: [{id: "shape", type: {parameters: ["Position2D"], returns: "SignedDistance"}, bounds: {dilate: "0.5"}}],
                outputs: [{id: "main", type: {parameters: ["Position2D"], returns: "SignedDistance"}, role: "generator.output"}],
            }"#,
            "fn main(p: vec2f) -> f32 { return shape(p - vec2f(0.5, 0.0)); }",
        )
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
