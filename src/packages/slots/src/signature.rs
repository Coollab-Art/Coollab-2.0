use crate::{
    Archetype, ArchetypePart, Domain, Encoding, Encodings, OptionId, Role, Shape, Side, SlotId,
    SlotType, TypeKind,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use utils::{Result, ResultExt, user_error};

/// The part of a slot the compiled code depends on: what changes what the
/// node receives or how it behaves. Its label and editing hints are for the
/// UI only, and live beside it.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct SlotContract {
    pub id: SlotId,
    pub slot_type: SlotType,
    pub encodings: Encodings,
    pub role: Option<Role>,
    /// Values outside it are never received.
    pub domain: Option<Domain>,
    /// No condition means always used.
    pub used_when: Option<Condition>,
    /// The value shapes the code, so it is part of the function's content id
    /// and changing it recompiles.
    pub compile_time: bool,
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

/// What a function takes and gives, in order. Declarations are user errors
/// when they fail [`Self::verify`]; a caller declaring its own nodes
/// re-classifies them as internal.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
pub struct Signature {
    pub inputs: Vec<SlotContract>,
    pub outputs: Vec<SlotContract>,
}

impl SlotContract {
    /// An input accepting `encodings`, best first, with no role, domain or
    /// condition.
    pub fn input(id: SlotId, slot_type: SlotType, encodings: Vec<Encoding>) -> Self {
        Self::new(id, slot_type, Encodings::Accepts(encodings))
    }

    /// An output producing `encoding`, or one decided only at runtime.
    pub fn output(id: SlotId, slot_type: SlotType, encoding: Option<Encoding>) -> Self {
        let encodings = encoding.map_or(Encodings::DecidedAtRuntime, Encodings::Produces);
        Self::new(id, slot_type, encodings)
    }

    pub fn with_role(self, role: Role) -> Self {
        Self {
            role: Some(role),
            ..self
        }
    }

    fn new(id: SlotId, slot_type: SlotType, encodings: Encodings) -> Self {
        Self {
            id,
            slot_type,
            encodings,
            role: None,
            domain: None,
            used_when: None,
            compile_time: false,
        }
    }
}

impl Signature {
    pub fn new() -> Self {
        Self::default()
    }

    /// Errors on the first slot that breaks a rule a declaration must follow.
    pub fn verify(&self) -> Result<()> {
        for (slots, side) in [(&self.inputs, Side::Input), (&self.outputs, Side::Output)] {
            verify_unique_ids(slots)?;
            for slot in slots {
                self.verify_slot(slot, side)
                    .with_context(|| format!("in slot `{}`", slot.id))?;
            }
        }
        verify_unique_archetype_parts(&self.inputs, &self.outputs)
    }

    /// The archetype the slots' parts make, if any.
    pub fn archetype(&self) -> Option<Archetype> {
        let parts: Vec<ArchetypePart> = self
            .inputs
            .iter()
            .chain(&self.outputs)
            .filter_map(|slot| match &slot.role {
                Some(Role::Archetype(part)) => Some(*part),
                _ => None,
            })
            .collect();
        Archetype::of(&parts)
    }

    fn verify_slot(&self, slot: &SlotContract, side: Side) -> Result<()> {
        verify_encodings(slot, side)?;
        verify_domain(slot)?;
        if let Some(role) = &slot.role {
            self.verify_role(slot, role, side)?;
        }
        if let Some(condition) = &slot.used_when {
            if side == Side::Output {
                return Err(user_error!(
                    "an output has no `used_when`: it is always produced"
                ));
            }
            self.verify_condition(slot, condition)?;
        }
        Ok(())
    }

    fn verify_role(&self, slot: &SlotContract, role: &Role, side: Side) -> Result<()> {
        if !role.accepts(&slot.slot_type) {
            return Err(user_error!(
                "a {:?} slot cannot play the {role:?} role",
                slot.slot_type
            ));
        }
        if let Some(expected) = role.side()
            && expected != side
        {
            return Err(user_error!(
                "the {role:?} role is played by an {expected:?}, not an {side:?}"
            ));
        }
        if let Role::RenderSize { for_outputs } = role {
            let image_outputs: Vec<&SlotId> = self
                .outputs
                .iter()
                .filter(|output| output.slot_type.shape() == Shape::Image)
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

    fn verify_condition(&self, slot: &SlotContract, condition: &Condition) -> Result<()> {
        let (controlling, options) = match condition {
            Condition::IsTrue(controlling) => (controlling, None),
            Condition::IsOneOf {
                slot: controlling,
                options,
            } => (controlling, Some(options)),
        };
        let Some(target) = self.inputs.iter().find(|input| &input.id == controlling) else {
            return Err(user_error!(
                "it is used depending on `{controlling}`, which is not an input"
            ));
        };
        if self.controls_itself(slot) {
            return Err(user_error!(
                "whether it is used depends, through `{controlling}`, on itself"
            ));
        }
        match (target.slot_type.kind(), options, target.slot_type.shape()) {
            (TypeKind::Bool, None, Shape::Single) => Ok(()),
            (TypeKind::Enum { options: declared }, Some(options), Shape::Single) => {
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

    /// Following `used_when` from `slot` leads back to it.
    fn controls_itself(&self, slot: &SlotContract) -> bool {
        let mut visited = HashSet::new();
        let mut current = slot;
        while let Some(condition) = &current.used_when {
            let controlling = match condition {
                Condition::IsTrue(controlling)
                | Condition::IsOneOf {
                    slot: controlling, ..
                } => controlling,
            };
            if controlling == &slot.id {
                return true;
            }
            if !visited.insert(controlling) {
                return false;
            }
            match self.inputs.iter().find(|input| &input.id == controlling) {
                Some(next) => current = next,
                None => return false,
            }
        }
        false
    }
}

fn verify_unique_ids(slots: &[SlotContract]) -> Result<()> {
    let mut seen = HashSet::new();
    match slots.iter().find(|slot| !seen.insert(&slot.id)) {
        Some(duplicate) => {
            Err(user_error!("two slots have the id `{}`", duplicate.id).fix("rename one of them"))
        }
        None => Ok(()),
    }
}

fn verify_encodings(slot: &SlotContract, side: Side) -> Result<()> {
    let kind = slot.slot_type.kind();
    let declared: Vec<_> = match (&slot.encodings, side) {
        (Encodings::Accepts(encodings), Side::Input) => encodings.iter().collect(),
        (Encodings::Produces(encoding), Side::Output) => vec![encoding],
        (Encodings::DecidedAtRuntime, Side::Output) => vec![],
        (encodings, side) => {
            return Err(user_error!(
                "an {side:?} cannot declare its encodings as {encodings:?}"
            ));
        }
    };
    let is_bundle = matches!(kind, TypeKind::Bundle(_));
    if is_bundle && !declared.is_empty() {
        return Err(user_error!("a Bundle declares no encoding: its members do"));
    }
    if !is_bundle && side == Side::Input && declared.is_empty() {
        return Err(
            user_error!("an input accepts no encoding").fix("list the encodings it accepts")
        );
    }
    match declared.iter().find(|encoding| !encoding.stores(kind)) {
        Some(foreign) => Err(user_error!("{foreign:?} does not store a {kind:?}")),
        None => Ok(()),
    }
}

fn verify_domain(slot: &SlotContract) -> Result<()> {
    let Some(domain) = &slot.domain else {
        return Ok(());
    };
    let kind = slot.slot_type.kind();
    if !kind.is_numeric() {
        return Err(user_error!("a {kind:?} has no domain"));
    }
    if !Domain::of_kind(kind).contains(domain) {
        return Err(user_error!(
            "its domain reaches outside what a {kind:?} holds"
        ));
    }
    Ok(())
}

fn verify_unique_archetype_parts(inputs: &[SlotContract], outputs: &[SlotContract]) -> Result<()> {
    let mut seen = HashSet::new();
    let duplicate = inputs
        .iter()
        .chain(outputs)
        .find_map(|slot| match &slot.role {
            Some(Role::Archetype(part)) if !seen.insert(*part) => Some(*part),
            _ => None,
        });
    match duplicate {
        Some(part) => Err(user_error!("two slots play {part:?}")),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ColorSpace, FloatWidth, IntWidth, NormalizedWidth};

    fn id(text: &str) -> SlotId {
        SlotId::new(text).unwrap()
    }

    fn number(name: &str) -> SlotContract {
        SlotContract::input(
            id(name),
            SlotType::single(TypeKind::Number).unwrap(),
            vec![Encoding::Number(FloatWidth::F32)],
        )
    }

    fn toggle(name: &str) -> SlotContract {
        SlotContract::input(
            id(name),
            SlotType::single(TypeKind::Bool).unwrap(),
            vec![Encoding::Bool],
        )
    }

    fn used_when(slot: SlotContract, controlling: &str) -> SlotContract {
        SlotContract {
            used_when: Some(Condition::IsTrue(id(controlling))),
            ..slot
        }
    }

    fn image_output(name: &str) -> SlotContract {
        let encoding = Encoding::SdrColor {
            width: NormalizedWidth::U8,
            space: ColorSpace::Srgb,
        };
        SlotContract::output(
            id(name),
            SlotType::image(TypeKind::SdrColor).unwrap(),
            Some(encoding),
        )
    }

    fn signature(inputs: Vec<SlotContract>) -> Signature {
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
    fn two_inputs_cannot_share_an_id() {
        assert!(
            signature(vec![number("radius"), number("radius")])
                .verify()
                .is_err()
        );
    }

    #[test]
    fn an_encoding_must_store_its_slots_kind() {
        let wrong = SlotContract {
            encodings: Encodings::Accepts(vec![Encoding::Bool]),
            ..number("radius")
        };
        assert!(signature(vec![wrong]).verify().is_err());
    }

    #[test]
    fn an_input_cannot_declare_what_it_produces() {
        let wrong = SlotContract {
            encodings: Encodings::DecidedAtRuntime,
            ..number("radius")
        };
        assert!(signature(vec![wrong]).verify().is_err());
    }

    #[test]
    fn a_condition_must_name_a_bool_or_enum_input() {
        let on_number = used_when(number("strength"), "radius");
        assert!(
            signature(vec![number("radius"), on_number])
                .verify()
                .is_err()
        );
        assert!(
            signature(vec![used_when(number("strength"), "missing")])
                .verify()
                .is_err()
        );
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
        let mode = SlotContract::input(
            id("mode"),
            SlotType::single(TypeKind::Enum {
                options: vec![fast()],
            })
            .unwrap(),
            vec![Encoding::Enum],
        );
        let on = |options: Vec<OptionId>| SlotContract {
            used_when: Some(Condition::IsOneOf {
                slot: id("mode"),
                options,
            }),
            ..number("speed")
        };
        assert!(
            signature(vec![mode.clone(), on(vec![fast()])])
                .verify()
                .is_ok()
        );
        assert!(
            signature(vec![mode.clone(), on(vec![OptionId::new("slow").unwrap()])])
                .verify()
                .is_err()
        );
        assert!(signature(vec![mode, on(vec![])]).verify().is_err());
    }

    #[test]
    fn a_role_must_accept_its_slots_type_and_side() {
        assert!(
            signature(vec![number("time").with_role(Role::CurrentTime)])
                .verify()
                .is_err()
        );
        let finished = SlotContract::input(
            id("done"),
            SlotType::single(TypeKind::Event).unwrap(),
            vec![Encoding::Event],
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
        let on_toggle = SlotContract {
            domain: Some(unit),
            ..toggle("glow")
        };
        assert!(signature(vec![on_toggle]).verify().is_err());
        let normalized = SlotContract::input(
            id("amount"),
            SlotType::single(TypeKind::Normalized).unwrap(),
            vec![Encoding::Normalized(NormalizedWidth::F32)],
        );
        let too_wide = SlotContract {
            domain: Some(Domain::inclusive(0.0, 2.0).unwrap()),
            ..normalized
        };
        assert!(signature(vec![too_wide]).verify().is_err());
    }

    #[test]
    fn an_archetype_part_is_played_once_and_on_its_side() {
        let from = || number("from").with_role(Role::Archetype(ArchetypePart::TransitionFrom));
        let twice = SlotContract {
            id: id("again"),
            ..from()
        };
        assert!(signature(vec![from(), twice]).verify().is_err());
        let on_an_output = Signature {
            inputs: vec![],
            outputs: vec![
                image_output("image").with_role(Role::Archetype(ArchetypePart::TransitionFrom)),
            ],
        };
        assert!(on_an_output.verify().is_err());
    }

    #[test]
    fn a_render_size_names_image_outputs_or_the_only_one() {
        let size = |outputs: Vec<SlotId>| {
            SlotContract::input(
                id("size"),
                SlotType::single(TypeKind::ImageSize).unwrap(),
                vec![Encoding::ImageSize(IntWidth::I32)],
            )
            .with_role(Role::RenderSize {
                for_outputs: outputs,
            })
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
        let transition = Signature {
            inputs: vec![
                part("from", ArchetypePart::TransitionFrom),
                part("to", ArchetypePart::TransitionTo),
                part("progress", ArchetypePart::TransitionProgress),
            ],
            outputs: vec![
                image_output("image").with_role(Role::Archetype(ArchetypePart::TransitionOutput)),
            ],
        };
        assert_eq!(transition.archetype(), Some(Archetype::Transition));
        assert_eq!(signature(vec![]).archetype(), None);
    }
}
