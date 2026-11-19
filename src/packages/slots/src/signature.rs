use crate::{
    Accepts, AlphaEncoding, Archetype, ArchetypePart, ColorProduces, Domain, Encoding,
    InheritedRole, OptionId, Part, Produced, Produces, Role, Shape, Side, SlotId, SlotType,
    TypeKind,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use utils::{Result, ResultExt, first_duplicate, user_error};

/// The part of an input the compiled code depends on: what changes what the
/// node receives or how it behaves. Its label and editing hints are for the
/// UI only, and live beside it.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct InputSlotContract {
    pub id: SlotId,
    pub slot_type: SlotType,
    /// Best first. A Bundle accepts none of its own - an empty list - its
    /// members do.
    pub accepts: Accepts,
    /// The input whose encoding this one shares, the earliest in their
    /// lists. Verified, but no conversion follows it yet.
    // TODO(Slots) `insert_conversions` agrees the inputs of a group on one
    // encoding, once a node declares one (a blend's two layers).
    pub same_encoding_as: Option<SlotId>,
    pub role: Option<Role>,
    /// Values outside it are never received.
    pub domain: Option<Domain>,
    /// An Enum's options, which are the slot's rather than its type's: they
    /// vary per slot, as a domain does. Empty for any other kind.
    pub options: Vec<OptionId>,
    /// No condition means always used.
    pub used_when: Option<Condition>,
    /// The value shapes the code, so it is part of the function's content id
    /// and changing it recompiles.
    pub compile_time: bool,
}

/// The part of an output the compiled code depends on.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct OutputSlotContract {
    pub id: SlotId,
    pub slot_type: SlotType,
    /// `AtRuntime` when known only from the data (`LoadImage` of a file of
    /// unknown colour space): the data carries it, and a conversion reads it
    /// at runtime. A Bundle produces none of its own: `AtRuntime`.
    pub produces: Produces,
    pub role: Option<Role>,
    /// Values outside it are never produced.
    pub domain: Option<Domain>,
    /// An Enum's options; empty for any other kind.
    pub options: Vec<OptionId>,
}

/// When an input is used, read from another input's value.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Condition {
    IsTrue(SlotId),
    IsOneOf {
        slot: SlotId,
        options: Vec<OptionId>,
    },
}

/// What a function takes and gives, in order. Its slots' ids are unique
/// across inputs and outputs. Declarations are user errors when they fail
/// [`Self::verify`]; a caller declaring its own nodes re-classifies them as
/// internal.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
pub struct Signature {
    pub inputs: Vec<InputSlotContract>,
    pub outputs: Vec<OutputSlotContract>,
}

impl InputSlotContract {
    /// An input accepting `accepts`, best first, with no role, domain or
    /// condition.
    pub fn new(id: SlotId, slot_type: SlotType, accepts: Accepts) -> Self {
        Self {
            id,
            slot_type,
            accepts,
            same_encoding_as: None,
            role: None,
            domain: None,
            options: Vec::new(),
            used_when: None,
            compile_time: false,
        }
    }

    pub fn with_role(self, role: Role) -> Self {
        Self {
            role: Some(role),
            ..self
        }
    }
}

impl OutputSlotContract {
    pub fn new(id: SlotId, slot_type: SlotType, produces: Produces) -> Self {
        Self {
            id,
            slot_type,
            produces,
            role: None,
            domain: None,
            options: Vec::new(),
        }
    }

    pub fn with_role(self, role: Role) -> Self {
        Self {
            role: Some(role),
            ..self
        }
    }
}

impl Condition {
    /// The input whose value decides.
    pub fn controlling_slot(&self) -> &SlotId {
        match self {
            Condition::IsTrue(slot) | Condition::IsOneOf { slot, .. } => slot,
        }
    }
}

impl Signature {
    pub fn new() -> Self {
        Self::default()
    }

    /// Errors on the first slot that breaks a rule a declaration must follow.
    pub fn verify(&self) -> Result<()> {
        if let Some(duplicate) = first_duplicate(self.slots().map(|(id, _)| id)) {
            return Err(
                user_error!("two slots have the id `{duplicate}`").fix("rename one of them")
            );
        }
        for input in &self.inputs {
            self.verify_input(input)
                .with_context(|| format!("in input `{}`", input.id))?;
        }
        for output in &self.outputs {
            self.verify_output(output)
                .with_context(|| format!("in output `{}`", output.id))?;
        }
        match first_duplicate(self.archetype_parts()) {
            Some(part) => Err(user_error!("two slots play {part:?}")),
            None => Ok(()),
        }
    }

    /// The archetype the slots' parts make, if any.
    pub fn archetype(&self) -> Option<Archetype> {
        let parts: Vec<ArchetypePart> = self.archetype_parts().collect();
        Archetype::of(&parts)
    }

    /// Every slot's id and role, inputs first.
    fn slots(&self) -> impl Iterator<Item = (&SlotId, Option<&Role>)> {
        let inputs = self
            .inputs
            .iter()
            .map(|input| (&input.id, input.role.as_ref()));
        let outputs = self
            .outputs
            .iter()
            .map(|output| (&output.id, output.role.as_ref()));
        inputs.chain(outputs)
    }

    fn archetype_parts(&self) -> impl Iterator<Item = ArchetypePart> {
        self.slots().filter_map(|(_, role)| match role {
            Some(Role::Archetype(part)) => Some(*part),
            _ => None,
        })
    }

    fn input(&self, id: &SlotId) -> Option<&InputSlotContract> {
        self.inputs.iter().find(|input| &input.id == id)
    }

    fn verify_input(&self, input: &InputSlotContract) -> Result<()> {
        self.verify_accepts(input)?;
        self.verify_same_encoding_as(input)?;
        verify_domain(&input.slot_type, input.domain.as_ref())?;
        verify_options(&input.slot_type, &input.options)?;
        if let Some(role) = &input.role {
            self.verify_role(&input.slot_type, role, Side::Input)?;
        }
        if let Some(condition) = &input.used_when {
            self.verify_condition(input, condition)?;
        }
        Ok(())
    }

    fn verify_output(&self, output: &OutputSlotContract) -> Result<()> {
        self.verify_produces(output)?;
        verify_domain(&output.slot_type, output.domain.as_ref())?;
        verify_options(&output.slot_type, &output.options)?;
        if let Some(role) = &output.role {
            self.verify_role(&output.slot_type, role, Side::Output)?;
        }
        Ok(())
    }

    /// What `input` accepts holds its kind, accepts something, reads only
    /// inputs that exist, and premultiplies only a type with alpha.
    fn verify_accepts(&self, input: &InputSlotContract) -> Result<()> {
        let Some(simple) = input.slot_type.as_simple() else {
            return match &input.accepts {
                Accepts::List(list) if list.is_empty() => Ok(()),
                Accepts::List(_) | Accepts::Color(_) => {
                    Err(user_error!("a Bundle declares no encoding: its members do"))
                }
            };
        };
        let kind = simple.kind();
        let colors = match &input.accepts {
            Accepts::List(list) => {
                verify_encodings(kind, list)?;
                verify_unsigned(list, input.domain.as_ref())?;
                return verify_alpha(&input.slot_type, list.iter().filter_map(Encoding::alpha));
            }
            Accepts::Color(colors) => colors,
        };
        if !matches!(kind, TypeKind::SdrColor | TypeKind::Color) {
            return Err(user_error!("a {kind:?} accepts no colour parts"));
        }
        for slot in [
            part_slot(&colors.spaces),
            part_slot(&colors.alphas),
            part_slot(&colors.widths),
        ]
        .into_iter()
        .flatten()
        {
            if self.input(slot).is_none() {
                return Err(user_error!(
                    "it reads its encoding from `{slot}`, which is not an input"
                ));
            }
        }
        if let Part::List(alphas) = &colors.alphas {
            verify_alpha(&input.slot_type, alphas.iter().copied())?;
        }
        match input.accepts.listed(kind) {
            Some(listed) if listed.is_empty() => Err(user_error!(
                "none of the colour encodings it lists can hold a {kind:?}"
            )
            .fix("list a float width, or sRGB in 8 bits")),
            Some(_) | None => Ok(()),
        }
    }

    /// The input `input` shares its encoding with exists, and is of its kind.
    fn verify_same_encoding_as(&self, input: &InputSlotContract) -> Result<()> {
        let Some(shared) = &input.same_encoding_as else {
            return Ok(());
        };
        match self.input(shared) {
            Some(other) if other.slot_type.single_kind() == input.slot_type.single_kind() => Ok(()),
            Some(_) => Err(user_error!(
                "it shares its encoding with `{shared}`, of another kind"
            )),
            None => Err(user_error!(
                "it shares its encoding with `{shared}`, which is not an input"
            )),
        }
    }

    /// What `output` produces holds its kind, reads only inputs that exist,
    /// and premultiplies only a type with alpha.
    fn verify_produces(&self, output: &OutputSlotContract) -> Result<()> {
        let Some(simple) = output.slot_type.as_simple() else {
            return match &output.produces {
                Produces::AtRuntime => Ok(()),
                _ => Err(user_error!("a Bundle declares no encoding: its members do")),
            };
        };
        let kind = simple.kind();
        let slots: Vec<&SlotId> = match &output.produces {
            Produces::Fixed(encoding) => {
                verify_encodings(kind, std::slice::from_ref(encoding))?;
                verify_unsigned(std::slice::from_ref(encoding), output.domain.as_ref())?;
                verify_alpha(&output.slot_type, encoding.alpha())?;
                Vec::new()
            }
            Produces::SameAs(slot) | Produces::NamedBy(slot) => vec![slot],
            Produces::AtRuntime => Vec::new(),
            Produces::Color(ColorProduces {
                space,
                alpha,
                width,
            }) => {
                if !matches!(kind, TypeKind::SdrColor | TypeKind::Color) {
                    return Err(user_error!("a {kind:?} produces no colour parts"));
                }
                if let Produced::Fixed(alpha) = alpha {
                    verify_alpha(&output.slot_type, Some(*alpha))?;
                }
                [
                    produced_slot(space),
                    produced_slot(alpha),
                    produced_slot(width),
                ]
                .into_iter()
                .flatten()
                .collect()
            }
        };
        match slots.into_iter().find(|slot| self.input(slot).is_none()) {
            Some(slot) => Err(user_error!(
                "it produces the encoding of `{slot}`, which is not an input"
            )),
            None => Ok(()),
        }
    }

    fn verify_role(&self, slot_type: &SlotType, role: &Role, side: Side) -> Result<()> {
        if !role.accepts(slot_type) {
            return Err(user_error!(
                "a {slot_type:?} slot cannot play the {role} role"
            ));
        }
        if let Some(expected) = role.side()
            && expected != side
        {
            return Err(user_error!(
                "the {role} role is played by an {expected:?}, not an {side:?}"
            ));
        }
        if let Role::Inherited(InheritedRole::RenderSize { for_outputs }) = role {
            let image_outputs: Vec<&SlotId> = self
                .outputs
                .iter()
                .filter(|output| {
                    output
                        .slot_type
                        .as_simple()
                        .is_some_and(|simple| simple.shape() == Shape::Image)
                })
                .map(|output| &output.id)
                .collect();
            if for_outputs.is_empty() && image_outputs.len() != 1 {
                return Err(user_error!(
                    "its render size names no output, but the scene has {} image outputs",
                    image_outputs.len()
                )
                .fix("name the outputs it is for"));
            }
            if let Some(other) = for_outputs
                .iter()
                .find(|output| !image_outputs.contains(output))
            {
                return Err(user_error!(
                    "its render size is for `{other}`, which is not an image output"
                ));
            }
        }
        Ok(())
    }

    fn verify_condition(&self, input: &InputSlotContract, condition: &Condition) -> Result<()> {
        let controlling = condition.controlling_slot();
        let options = match condition {
            Condition::IsTrue(_) => None,
            Condition::IsOneOf { options, .. } => Some(options),
        };
        let Some(target) = self.input(controlling) else {
            return Err(user_error!(
                "it is used depending on `{controlling}`, which is not an input"
            ));
        };
        if self.controls_itself(input) {
            return Err(user_error!(
                "whether it is used depends, through `{controlling}`, on itself"
            ));
        }
        let target_kind = target.slot_type.single_kind();
        match (target_kind, options) {
            (Some(TypeKind::Bool), None) => Ok(()),
            (Some(TypeKind::Enum), Some(options)) => {
                let declared = &target.options;
                if options.is_empty() {
                    return Err(user_error!(
                        "it is used for none of `{controlling}`'s options"
                    ));
                }
                match options.iter().find(|option| !declared.contains(option)) {
                    Some(unknown) => Err(user_error!("`{controlling}` has no option `{unknown}`")),
                    None => Ok(()),
                }
            }
            _ => Err(user_error!(
                "it is used depending on `{controlling}`, which is neither a Bool nor an Enum"
            )),
        }
    }

    /// Following `used_when` from `input` leads back to it.
    fn controls_itself(&self, input: &InputSlotContract) -> bool {
        let mut visited = HashSet::new();
        let mut current = input;
        while let Some(condition) = &current.used_when {
            let controlling = condition.controlling_slot();
            if controlling == &input.id {
                return true;
            }
            if !visited.insert(controlling) {
                return false;
            }
            match self.input(controlling) {
                Some(next) => current = next,
                None => return false,
            }
        }
        false
    }
}

fn verify_encodings(kind: &TypeKind, declared: &[Encoding]) -> Result<()> {
    if declared.is_empty() {
        return Err(user_error!("it lists no encoding").fix("list the encodings it accepts"));
    }
    match declared.iter().find(|encoding| !encoding.stores(kind)) {
        Some(foreign) => Err(user_error!("{foreign:?} does not store a {kind:?}")),
        None => Ok(()),
    }
}

/// A premultiplied alpha needs an alpha to multiply by.
fn verify_alpha(
    slot_type: &SlotType,
    alphas: impl IntoIterator<Item = AlphaEncoding>,
) -> Result<()> {
    let has_alpha = slot_type
        .as_simple()
        .is_some_and(|simple| simple.wrappers().with_alpha);
    let premultiplies = alphas
        .into_iter()
        .any(|alpha| alpha == AlphaEncoding::Premultiplied);
    if premultiplies && !has_alpha {
        return Err(user_error!("a colour without alpha is never premultiplied"));
    }
    Ok(())
}

fn part_slot<T>(part: &Part<T>) -> Option<&SlotId> {
    match part {
        Part::NamedBy(slot) => Some(slot),
        Part::List(_) => None,
    }
}

fn produced_slot<T>(produced: &Produced<T>) -> Option<&SlotId> {
    match produced {
        Produced::SameAs(slot) | Produced::NamedBy(slot) => Some(slot),
        Produced::Fixed(_) | Produced::AtRuntime => None,
    }
}

fn verify_options(slot_type: &SlotType, options: &[OptionId]) -> Result<()> {
    let is_enum = slot_type
        .as_simple()
        .is_some_and(|simple| *simple.kind() == TypeKind::Enum);
    match (is_enum, options.is_empty()) {
        (true, true) => Err(user_error!("an Enum has no option").fix("list its options")),
        (false, false) => Err(user_error!(
            "a {slot_type:?} has no options: only an Enum has"
        )),
        (true, false) => match first_duplicate(options) {
            Some(duplicate) => Err(user_error!("it has the option `{duplicate}` twice")),
            None => Ok(()),
        },
        (false, true) => Ok(()),
    }
}

/// An unsigned width holds only a slot that never receives a negative value.
fn verify_unsigned(declared: &[Encoding], domain: Option<&Domain>) -> Result<()> {
    if !declared.iter().any(Encoding::is_unsigned) {
        return Ok(());
    }
    match domain {
        Some(domain) if Domain::NON_NEGATIVE.contains(domain) => Ok(()),
        _ => Err(
            user_error!("an unsigned encoding needs a domain at or above 0")
                .fix("declare its domain, or a signed width"),
        ),
    }
}

fn verify_domain(slot_type: &SlotType, domain: Option<&Domain>) -> Result<()> {
    let Some(domain) = domain else {
        return Ok(());
    };
    let of_kind = slot_type
        .as_simple()
        .and_then(|simple| Domain::of_kind(simple.kind()));
    let Some(of_kind) = of_kind else {
        return Err(user_error!("a {slot_type:?} has no domain"));
    };
    if !of_kind.contains(domain) {
        return Err(user_error!(
            "its domain reaches outside what a {slot_type:?} holds"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BoolWidth, ClockRole, ColorSpace, FloatWidth, IntWidth, NormalizedWidth};

    fn id(text: &str) -> SlotId {
        SlotId::new(text).unwrap()
    }

    fn number(name: &str) -> InputSlotContract {
        InputSlotContract::new(
            id(name),
            SlotType::single(TypeKind::Number),
            Accepts::List(vec![Encoding::Number(FloatWidth::F32)]),
        )
    }

    fn toggle(name: &str) -> InputSlotContract {
        InputSlotContract::new(
            id(name),
            SlotType::single(TypeKind::Bool),
            Accepts::List(vec![Encoding::Bool(BoolWidth::Native)]),
        )
    }

    fn used_when(input: InputSlotContract, controlling: &str) -> InputSlotContract {
        InputSlotContract {
            used_when: Some(Condition::IsTrue(id(controlling))),
            ..input
        }
    }

    fn image_output(name: &str) -> OutputSlotContract {
        let encoding = Encoding::SdrColor {
            width: NormalizedWidth::U8,
            space: ColorSpace::Srgb,
            alpha: AlphaEncoding::Straight,
        };
        OutputSlotContract::new(
            id(name),
            SlotType::image(TypeKind::SdrColor),
            Produces::Fixed(encoding),
        )
    }

    fn signature(inputs: Vec<InputSlotContract>) -> Signature {
        Signature {
            inputs,
            outputs: vec![image_output("image")],
        }
    }

    #[test]
    fn a_well_formed_signature_verifies() {
        let gated = used_when(number("glow_radius"), "glow");
        assert!(signature(vec![toggle("glow"), gated]).verify().is_ok());
    }

    #[test]
    fn two_slots_cannot_share_an_id_even_on_both_sides() {
        assert!(
            signature(vec![number("radius"), number("radius")])
                .verify()
                .is_err()
        );
        assert!(signature(vec![number("image")]).verify().is_err());
    }

    #[test]
    fn an_encoding_must_store_its_slots_kind() {
        let wrong = InputSlotContract {
            accepts: Accepts::List(vec![Encoding::Bool(BoolWidth::Native)]),
            ..number("radius")
        };
        assert!(signature(vec![wrong]).verify().is_err());
    }

    #[test]
    fn an_input_accepts_at_least_one_encoding() {
        let wrong = InputSlotContract {
            accepts: Accepts::List(vec![]),
            ..number("radius")
        };
        assert!(signature(vec![wrong]).verify().is_err());
    }

    /// A colour without alpha has nothing to premultiply by.
    #[test]
    fn a_colour_without_alpha_is_never_premultiplied() {
        let premultiplied = |slot_type: SlotType| {
            InputSlotContract::new(
                id("tint"),
                slot_type,
                Accepts::only(Encoding::SdrColor {
                    width: NormalizedWidth::U8,
                    space: ColorSpace::Srgb,
                    alpha: AlphaEncoding::Premultiplied,
                }),
            )
        };
        let opaque = premultiplied(SlotType::single(TypeKind::SdrColor));
        assert!(signature(vec![opaque]).verify().is_err());
        let with_alpha = premultiplied(SlotType::Simple(
            crate::SimpleType::single(TypeKind::SdrColor).with_alpha(),
        ));
        assert!(signature(vec![with_alpha]).verify().is_ok());
    }

    #[test]
    fn a_condition_must_name_a_bool_or_enum_input() {
        let on_number = used_when(number("strength"), "radius");
        assert!(
            signature(vec![number("radius"), on_number])
                .verify()
                .is_err()
        );
        let on_nothing = used_when(number("strength"), "missing");
        assert!(signature(vec![on_nothing]).verify().is_err());
    }

    #[test]
    fn conditions_cannot_loop() {
        assert!(
            signature(vec![used_when(toggle("glow"), "glow")])
                .verify()
                .is_err()
        );
        let first = used_when(toggle("first"), "second");
        let second = used_when(toggle("second"), "first");
        assert!(signature(vec![first, second]).verify().is_err());
    }

    #[test]
    fn a_condition_on_an_enum_names_its_options() {
        let fast = || OptionId::new("fast").unwrap();
        let mode_type = SlotType::single(TypeKind::Enum);
        let mode = InputSlotContract {
            options: vec![fast()],
            ..InputSlotContract::new(id("mode"), mode_type, Accepts::List(vec![Encoding::Enum]))
        };
        let on = |options: Vec<OptionId>| InputSlotContract {
            used_when: Some(Condition::IsOneOf {
                slot: id("mode"),
                options,
            }),
            ..number("speed")
        };
        let slow = OptionId::new("slow").unwrap();
        assert!(
            signature(vec![mode.clone(), on(vec![fast()])])
                .verify()
                .is_ok()
        );
        assert!(
            signature(vec![mode.clone(), on(vec![slow])])
                .verify()
                .is_err()
        );
        assert!(signature(vec![mode, on(vec![])]).verify().is_err());
    }

    #[test]
    fn only_an_enum_has_options_and_it_has_distinct_ones() {
        let fast = || OptionId::new("fast").unwrap();
        let mode = |options| InputSlotContract {
            options,
            ..InputSlotContract::new(
                id("mode"),
                SlotType::single(TypeKind::Enum),
                Accepts::List(vec![Encoding::Enum]),
            )
        };
        assert!(signature(vec![mode(vec![fast()])]).verify().is_ok());
        assert!(signature(vec![mode(vec![])]).verify().is_err());
        assert!(
            signature(vec![mode(vec![fast(), fast()])])
                .verify()
                .is_err()
        );
        let number_with_options = InputSlotContract {
            options: vec![fast()],
            ..number("speed")
        };
        assert!(signature(vec![number_with_options]).verify().is_err());
    }

    /// Being unsigned is a domain: a `u32` holds only a non-negative slot.
    #[test]
    fn an_unsigned_encoding_needs_a_non_negative_domain() {
        let count = |domain| InputSlotContract {
            domain,
            ..InputSlotContract::new(
                id("count"),
                SlotType::single(TypeKind::Integer),
                Accepts::List(vec![Encoding::Integer(IntWidth::U32)]),
            )
        };
        let natural = Domain::NON_NEGATIVE;
        assert!(signature(vec![count(Some(natural))]).verify().is_ok());
        assert!(signature(vec![count(None)]).verify().is_err());
        let any_sign = Domain::inclusive(-1.0, 1.0).unwrap();
        assert!(signature(vec![count(Some(any_sign))]).verify().is_err());
    }

    #[test]
    fn a_role_must_accept_its_slots_type_and_side() {
        let time = number("time").with_role(Role::Inherited(InheritedRole::Clock(
            ClockRole::CurrentTime,
        )));
        assert!(signature(vec![time]).verify().is_err());
        let event = SlotType::single(TypeKind::Event);
        let finished = InputSlotContract::new(
            id("done"),
            event,
            Accepts::List(vec![Encoding::Event(BoolWidth::Native)]),
        );
        assert!(
            signature(vec![finished.with_role(Role::Finished)])
                .verify()
                .is_err()
        );
    }

    #[test]
    fn a_domain_belongs_to_a_numeric_kind_and_inside_its_restriction() {
        let unit = Domain::inclusive(0.0, 1.0).unwrap();
        let on_toggle = InputSlotContract {
            domain: Some(unit),
            ..toggle("glow")
        };
        assert!(signature(vec![on_toggle]).verify().is_err());
        let normalized = InputSlotContract::new(
            id("amount"),
            SlotType::single(TypeKind::Normalized),
            Accepts::List(vec![Encoding::Normalized(NormalizedWidth::F32)]),
        );
        let too_wide = InputSlotContract {
            domain: Some(Domain::inclusive(0.0, 2.0).unwrap()),
            ..normalized
        };
        assert!(signature(vec![too_wide]).verify().is_err());
    }

    #[test]
    fn an_archetype_part_is_played_once_and_on_its_side() {
        let from = || number("from").with_role(Role::Archetype(ArchetypePart::TransitionFrom));
        let twice = InputSlotContract {
            id: id("again"),
            ..from()
        };
        assert!(signature(vec![from(), twice]).verify().is_err());
        let misplaced =
            image_output("image").with_role(Role::Archetype(ArchetypePart::TransitionFrom));
        let on_an_output = Signature {
            inputs: vec![],
            outputs: vec![misplaced],
        };
        assert!(on_an_output.verify().is_err());
    }

    #[test]
    fn a_render_size_names_image_outputs_or_the_only_one() {
        let size = |outputs: Vec<SlotId>| {
            InputSlotContract::new(
                id("size"),
                SlotType::single(TypeKind::ImageSize),
                Accepts::List(vec![Encoding::ImageSize(IntWidth::I32)]),
            )
            .with_role(Role::Inherited(InheritedRole::RenderSize {
                for_outputs: outputs,
            }))
        };
        assert!(signature(vec![size(vec![id("image")])]).verify().is_ok());
        assert!(signature(vec![size(vec![])]).verify().is_ok());
        assert!(signature(vec![size(vec![id("depth")])]).verify().is_err());
        let two_images = Signature {
            inputs: vec![size(vec![])],
            outputs: vec![image_output("left"), image_output("right")],
        };
        assert!(two_images.verify().is_err());
    }

    #[test]
    fn the_archetype_comes_from_the_parts() {
        let part = |name: &str, part| number(name).with_role(Role::Archetype(part));
        let output =
            image_output("image").with_role(Role::Archetype(ArchetypePart::TransitionOutput));
        let transition = Signature {
            inputs: vec![
                part("from", ArchetypePart::TransitionFrom),
                part("to", ArchetypePart::TransitionTo),
                part("progress", ArchetypePart::TransitionProgress),
            ],
            outputs: vec![output],
        };
        assert_eq!(transition.archetype(), Some(Archetype::Transition));
        assert_eq!(signature(vec![]).archetype(), None);
    }
}
