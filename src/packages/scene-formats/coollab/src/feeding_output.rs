//! Which output of a placement nested in an input feeds that input: derived from the input and the
//! placed scene's interface, never stored, so it survives a scene picked in place of another and a
//! new version renaming its outputs. Only where the derivation cannot tell - several outputs fit
//! the input - does the output the user wired it from count, kept as the placement's
//! `scene_format::NestedPlacement::chosen_output`. See `375-Derived Feeding Outputs.md`.

use crate::switcher::layer_function_inputs;
use slots::{ArchetypePart, InputSlot, Interface, OutputSlot, PlugEnd, PlugInto, SlotId, SlotPath};
use utils::{Result, user_error};

/// The input a placement is nested in, as what its output must feed.
#[derive(Clone, Copy)]
pub enum FedInput<'a> {
    /// The input `slot` of `holder`: a scene's, or an Input UiNode's own.
    Slot {
        slot: &'a InputSlot,
        holder: &'a Interface,
    },
    /// A layer's transition or blend, which it reads from the output playing `part`.
    Playing(ArchetypePart),
}

impl FedInput<'_> {
    /// The input `input` of a Switcher's layer: its transition or its blend. `None` for any other.
    pub fn of_layer(input: &SlotId) -> Option<Self> {
        (layer_function_inputs().into_iter())
            .find(|function| function.id == *input)
            .map(|function| FedInput::Playing(function.output))
    }
}

/// The output of `candidate`, the interface of the scene `name`, feeding `into`: the one playing
/// the part `into` reads, else its only output, else the only one plugging into `into`'s type,
/// else - several fitting it, or none - `chosen` where it is one of them, else the scene's one main
/// output among them ([`Interface::main_outputs`]). A user error where the scene has no output to
/// give, none playing the part read, or several it cannot tell apart; and for an input calling it
/// on each row, where it does not fit it.
pub fn output_feeding<'c>(
    into: FedInput,
    name: &str,
    candidate: &'c Interface,
    chosen: Option<&SlotId>,
) -> Result<&'c OutputSlot> {
    let (slot, holder) = match into {
        FedInput::Playing(part) => {
            return candidate.output_playing(part).ok_or_else(|| {
                user_error!("'{name}' has no output playing {part}")
                    .fix("pick another one in the layer's Inspector")
            });
        }
        FedInput::Slot { slot, holder } => (slot, holder),
    };
    if slot.contract.is_called_on_rows() {
        let bound = holder.unbound_binding().bound_types;
        slot.contract.verify_called_on_rows(candidate, &bound)?;
    }
    match candidate.outputs.as_slice() {
        [] => {
            return Err(user_error!("'{name}' gives nothing to feed an input with")
                .fix("pick a scene with an output"));
        }
        [only] => return Ok(only),
        [..] => {}
    }
    let fitting: Vec<&OutputSlot> = (candidate.outputs.iter())
        .filter(|output| plugs_into(output, slot, holder))
        .collect();
    let among = if fitting.is_empty() {
        candidate.outputs.iter().collect()
    } else {
        fitting
    };
    if let [only] = among[..] {
        return Ok(only);
    }
    let named = |id: &SlotId| {
        among
            .iter()
            .copied()
            .find(|output| output.contract.id == *id)
    };
    if let Some(chosen) = chosen.and_then(named) {
        return Ok(chosen);
    }
    let main: Vec<&OutputSlot> = (candidate.main_outputs().into_iter())
        .filter(|output| named(&output.contract.id).is_some())
        .collect();
    if let [main] = main[..] {
        return Ok(main);
    }
    let input = &slot.contract.id;
    Err(user_error!(
        "'{name}' has several outputs that could feed '{input}', and nothing says which"
    )
    .fix(format!(
        "wire the output you want into '{input}', then collapse it into the input"
    )))
}

/// Whether `output` plugs into the input `slot` of `holder`, at the types they declare.
fn plugs_into(output: &OutputSlot, slot: &InputSlot, holder: &Interface) -> bool {
    let slot_type = output.contract.slot_type();
    let from = PlugEnd::of_output(&slot_type, Some(&output.contract));
    let path = SlotPath::of_slot(slot.contract.id.clone());
    let label = slot.label(Default::default());
    match holder.plug_into(&path, &label, from, None, |_| None) {
        PlugInto::Allowed(_) | PlugInto::Bridged { .. } => true,
        PlugInto::Refused { .. } => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::prelude::ColorValue;
    use slots::{
        AcceptedEncodings, Encoding, InputSlotContract, LeafType, OutputSlotContract,
        ProducedEncoding, Role, ValueType,
    };

    fn id(text: &str) -> SlotId {
        SlotId::new(text).unwrap()
    }

    fn output(name: &str, leaf: LeafType, part: Option<ArchetypePart>) -> OutputSlot {
        let contract = OutputSlotContract::new(id(name), leaf, ProducedEncoding::AtRuntime);
        OutputSlot::new(match part {
            Some(part) => contract.with_role(Role::Archetype(part)),
            None => contract,
        })
    }

    fn number() -> LeafType {
        LeafType::single(ValueType::Number)
    }

    fn of_outputs(outputs: Vec<OutputSlot>) -> Interface {
        Interface {
            inputs: Vec::new(),
            outputs,
        }
    }

    /// A scene of one input `input` taking an image, and the input.
    fn image_holder() -> (Interface, InputSlot) {
        let input = InputSlot::new(InputSlotContract::read_by_code(
            id("input"),
            LeafType::IMAGE,
            ColorValue::ENCODING,
        ));
        let holder = Interface {
            inputs: vec![input.clone()],
            outputs: Vec::new(),
        };
        (holder, input)
    }

    /// A scene of one input `input` taking a number, and the input.
    fn number_holder() -> (Interface, InputSlot) {
        let input = InputSlot::new(InputSlotContract::new(
            id("input"),
            number(),
            AcceptedEncodings::only(Encoding::of_cpu_value(ValueType::Number).unwrap()),
        ));
        let holder = Interface {
            inputs: vec![input.clone()],
            outputs: Vec::new(),
        };
        (holder, input)
    }

    fn fed<'a>(holder: &'a Interface, slot: &'a InputSlot) -> FedInput<'a> {
        FedInput::Slot { slot, holder }
    }

    fn feeding(into: FedInput, candidate: &Interface, chosen: Option<&str>) -> Result<String> {
        let chosen = chosen.map(id);
        output_feeding(into, "candidate", candidate, chosen.as_ref())
            .map(|output| output.contract.id.to_string())
    }

    /// A layer reads the output playing its part, whatever its id and whatever was chosen.
    #[test]
    fn a_layer_reads_the_output_playing_its_part() {
        let transition = of_outputs(vec![
            output("extra", LeafType::IMAGE, None),
            output(
                "image",
                LeafType::IMAGE,
                Some(ArchetypePart::TransitionOutput),
            ),
        ]);
        let into = FedInput::of_layer(&crate::transition_input()).unwrap();
        assert_eq!(feeding(into, &transition, Some("extra")).unwrap(), "image");
        let blend = FedInput::of_layer(&crate::blend_input()).unwrap();
        assert!(feeding(blend, &transition, None).is_err());
        assert!(FedInput::of_layer(&id("selection")).is_none());
    }

    /// A scene's only output feeds the input, a stale choice naming another left unread.
    #[test]
    fn a_single_output_feeds_whatever_was_chosen() {
        let (holder, slot) = image_holder();
        let candidate = of_outputs(vec![output("image", LeafType::IMAGE, None)]);
        let into = fed(&holder, &slot);
        assert_eq!(feeding(into, &candidate, None).unwrap(), "image");
        assert_eq!(feeding(into, &candidate, Some("main")).unwrap(), "image");
    }

    /// Of several outputs, the only one plugging into the input feeds it, ahead of a choice
    /// naming one that does not plug.
    #[test]
    fn the_only_output_fitting_the_input_feeds_it() {
        let (holder, slot) = number_holder();
        let candidate = of_outputs(vec![
            output("image", LeafType::IMAGE, None),
            output("level", number(), None),
        ]);
        let into = fed(&holder, &slot);
        assert_eq!(feeding(into, &candidate, None).unwrap(), "level");
        assert_eq!(feeding(into, &candidate, Some("image")).unwrap(), "level");
    }

    /// Several outputs fitting the input: the one chosen where it is one of them, else the main
    /// one, else an error.
    #[test]
    fn a_choice_counts_only_where_several_outputs_fit() {
        let (holder, slot) = image_holder();
        let into = fed(&holder, &slot);
        let with_main = of_outputs(vec![
            output("mask", LeafType::IMAGE, None),
            output(
                "image",
                LeafType::IMAGE,
                Some(ArchetypePart::GeneratorOutput),
            ),
        ]);
        assert_eq!(feeding(into, &with_main, Some("mask")).unwrap(), "mask");
        assert_eq!(feeding(into, &with_main, None).unwrap(), "image");
        assert_eq!(feeding(into, &with_main, Some("main")).unwrap(), "image");
        let alike = of_outputs(vec![
            output("left", LeafType::IMAGE, None),
            output("right", LeafType::IMAGE, None),
        ]);
        assert_eq!(feeding(into, &alike, Some("right")).unwrap(), "right");
        assert!(feeding(into, &alike, None).is_err());
        assert!(feeding(into, &alike, Some("main")).is_err());
    }

    #[test]
    fn a_scene_without_outputs_feeds_nothing() {
        let (holder, slot) = image_holder();
        assert!(feeding(fed(&holder, &slot), &of_outputs(Vec::new()), None).is_err());
    }
}
