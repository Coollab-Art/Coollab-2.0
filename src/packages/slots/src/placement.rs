//! What placing a scene makes of its interface, from the types wired into its
//! inputs: the one rule the compile builds a placement by, and the editor
//! draws its pins by, so the two cannot disagree. See
//! `260-Generic Interfaces.md`.

use crate::{
    AlphaForwarding, Application, AppliedInput, ArchetypePart, Arriving, BoundTypes, Bridge,
    Carrier, CodeEncoding, Conversion, Dimension, Form, Interface, LiftedAlpha, Offer,
    OutputSlotContract, Plug, PlugEnd, PlugTo, QuickFix, ResolvedValueConversion, Role, SlotId,
    SlotPath, SlotType, applied_code_encoding, placed_output, plug, refusal_error,
};
use utils::{Error, Result, internal_error, user_error};

/// A scene's interface at one placement: its generic inputs bound, and the type each output gives
/// there.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Placement {
    /// Its generic inputs bound, and the inputs whose code applies a function wired into it by
    /// type (lifted, or by the domain rule) bound to that function's type.
    pub bound_types: BoundTypes,
    /// Each output's type, in order.
    pub output_types: Vec<SlotType>,
}

/// What wiring an output into an input of an interface takes
/// ([`Interface::plug_into`]).
#[derive(Clone, Debug)]
pub enum PlugInto {
    /// Through what the offer offers, each part at its default unless the
    /// wire chooses another; nothing when the two types are the same.
    Allowed(Offer),
    /// Through the scenes of `bridge`, placed on the wire, then what `offer` offers
    /// ([`Plug::Bridged`]).
    Bridged { bridge: Bridge, offer: Offer },
    /// It does not plug: why, and the scenes that could be inserted between them.
    Refused { error: Error, fixes: Vec<QuickFix> },
}

impl PlugInto {
    fn refused(error: Error) -> Self {
        PlugInto::Refused {
            error,
            fixes: Vec::new(),
        }
    }
}

impl Interface {
    /// What wiring `from` into `input`, labelled `label`, takes: the type
    /// `input` has once the scene is placed with the wire, in the dimension `placed_in` where the
    /// scene placing it has one ([`Self::placement`]) - its other inputs
    /// as `arriving` says, a generic one nothing is wired into at the type it
    /// declares - then [`plug()`] between the two ends.
    pub fn plug_into(
        &self,
        input: &SlotPath,
        label: &str,
        from: PlugEnd<'_>,
        placed_in: Option<Dimension>,
        arriving: impl Fn(&SlotId) -> Option<Arriving>,
    ) -> PlugInto {
        let wired_whole = input.member.is_root();
        let placement = self.placement(placed_in, |slot| {
            if wired_whole && *slot == input.slot {
                // What a wire takes depends on the types it binds alone, which no encoding
                // changes.
                return Some(Arriving::encoding_unknown(from.slot_type.clone()));
            }
            let contract = &self.input(slot.as_str())?.contract;
            arriving(slot).or_else(|| {
                (contract.is_generic()).then(|| Arriving::encoding_unknown(contract.slot_type()))
            })
        });
        let placement = match placement {
            Ok(placement) => placement,
            Err(error) => return PlugInto::refused(error),
        };
        let Some(slot) = self.input(input.slot.as_str()) else {
            return PlugInto::refused(internal_error!(
                "wiring into '{}', which its scene does not declare",
                input.slot
            ));
        };
        let bound = match slot.contract.bound_type(&placement.bound_types) {
            Ok(bound) => bound,
            Err(error) => {
                return PlugInto::refused(error.context(format!("wiring into '{}'", input.slot)));
            }
        };
        let Some(to_type) = bound.member_type(&input.member) else {
            return PlugInto::refused(internal_error!(
                "wiring into a member of '{}' its type does not have",
                input.slot
            ));
        };
        let size_inputs = self.image_size_inputs();
        let bound_types = &placement.bound_types;
        let to = PlugTo::of_input(
            &to_type,
            self.input_contract_at(input),
            bound_types.dimension(),
            &size_inputs,
            bound_types.lifted_alpha(input),
        );
        match plug(from, to) {
            Plug::Allowed(offer) => PlugInto::Allowed(offer),
            Plug::Bridged { bridge, offer } => PlugInto::Bridged { bridge, offer },
            Plug::Refused(refusal) => PlugInto::Refused {
                error: refusal_error(from.slot_type, &to_type, label, &refusal),
                fixes: refusal.fixes().to_vec(),
            },
        }
    }

    /// Its placement where `arriving` says what is wired whole into each input, its generic and
    /// dimension-following slots bound as `Self::bind` binds them, `placed_in` the dimension of
    /// the scene placing it where it has one, and the encoding of each function it applies by the
    /// domain rule solved (`BoundTypes::applied_encoding`). Errs as the user's on a wire into an
    /// input no wire feeds ([`crate::InputSlotContract::takes_a_wire`]), a generic input it cannot
    /// bind (`Self::bind`), or a Table or a column wired into an input taking one value
    /// ([`rows_into_one_value`]).
    pub fn placement(
        &self,
        placed_in: Option<Dimension>,
        arriving: impl Fn(&SlotId) -> Option<Arriving>,
    ) -> Result<Placement> {
        let mut bound_types = self.bind(placed_in, &arriving)?;
        // The inputs whose code applies a function wired into it by type, with what is wired.
        let mut applied = Vec::new();
        for input in self.positional_inputs() {
            let contract = &input.contract;
            let Some(Arriving {
                slot_type: wired, ..
            }) = arriving(&contract.id)
            else {
                continue;
            };
            if !contract.takes_a_wire() {
                return Err(refused_wire_into_value_only(
                    &input.label(bound_types.dimension()),
                ));
            }
            if let Some(input) = contract.applied(&wired, bound_types.dimension()) {
                applied.push(input);
                bound_types.insert(contract.id.clone(), wired);
                continue;
            }
            let takes_one_value = (contract.bound_type(&bound_types)?.as_leaf())
                .is_some_and(|leaf| *leaf.form() == Form::Value);
            if takes_one_value && wired.is_rows() {
                return Err(rows_into_one_value(&input.label(bound_types.dimension())));
            }
        }
        bound_types.applied_encodings = self.applied_encodings(&bound_types, &arriving)?;
        if let Some(subject) = self.alpha_forwarding_subject(&mut applied, bound_types.dimension())
        {
            let chosen = arriving(&subject.id).and_then(|arriving| arriving.conversion);
            let conversion =
                self.straight_read_conversion(subject, chosen.as_ref(), &bound_types)?;
            subject.straight_read_conversion = Some(conversion);
            bound_types.alpha_forwarding = Some(AlphaForwarding {
                subject: subject.id.clone(),
                straight_read_conversion: conversion,
            });
        }
        let output_types = self
            .outputs
            .iter()
            .map(|output| output_type_where_applied(&output.contract, &bound_types, &applied))
            .collect::<Result<_>>()?;
        Ok(Placement {
            bound_types,
            output_types,
        })
    }

    /// Whether `input` is the subject whose alpha what it computes carries on, in `dimension`: it
    /// plays `modifier.input` - and only it, never another colour input, a palette - its code
    /// reads one value of it, of no alpha (a Brick handling alpha itself declares alpha there), in
    /// a space known when compiling, and it computes a colour. What is lifted into it with alpha is
    /// read straight, and its colours take that alpha, times their own
    /// (`AppliedInput::straight_read_conversion`). A Brick sampling a function wired into its
    /// subject forwards nothing: it handles alpha itself. See `357-Alpha Forwarding.md`.
    pub fn forwards_alpha_through(&self, input: &SlotId, dimension: Dimension) -> bool {
        let Some(contract) = self.input(input.as_str()).map(|slot| &slot.contract) else {
            return false;
        };
        let is_the_subject = contract.role == Some(Role::Archetype(ArchetypePart::ModifierInput));
        // TODO(Color) Forward the alpha of a subject read in a space chosen at runtime
        // (`CodeEncoding::ColorSpaceAtRuntime`), which the compiler's straight read of it does not
        // convert yet (`add_subject_part`).
        let reads_one_value_of_no_alpha = contract.leaf_in(dimension).is_some_and(|leaf| {
            leaf.carrier() == Carrier::Code
                && *leaf.slot_type.form() == Form::Value
                && !leaf.slot_type.wrappers().with_alpha
                && !matches!(
                    leaf.code_encoding,
                    Some(CodeEncoding::ColorSpaceAtRuntime { .. })
                )
        });
        let computes_a_colour = (self.outputs.iter()).any(|output| {
            (output.contract.leaf_in(dimension)).is_some_and(|leaf| {
                leaf.carrier() == Carrier::Code && leaf.slot_type.value_type().is_color()
            })
        });
        is_the_subject && reads_one_value_of_no_alpha && computes_a_colour
    }

    /// Which input of `applied` is the subject whose alpha it forwards in `dimension`: its subject,
    /// a function with alpha lifted into it ([`Self::forwards_alpha_through`]). None where it is
    /// called by the domain rule: what it computes is then the function wired into its domain
    /// input.
    fn alpha_forwarding_subject<'a>(
        &self,
        applied: &'a mut [AppliedInput],
        dimension: Dimension,
    ) -> Option<&'a mut AppliedInput> {
        if (applied.iter()).any(|input| input.application == Application::ByDomainRule) {
            return None;
        }
        applied.iter_mut().find(|input| {
            input.application == Application::Lifted
                && input.wired.wrappers().with_alpha
                && self.forwards_alpha_through(&input.id, dimension)
        })
    }

    /// What `subject`, forwarding its alpha, reads of the colour lifted into it at a placement
    /// binding `bound_types`: what the wire into it chose, `chosen`, each part at its default
    /// where it chose none or what it chose is no longer offered, which wiring it warns of.
    fn straight_read_conversion(
        &self,
        subject: &AppliedInput,
        chosen: Option<&Conversion>,
        bound_types: &BoundTypes,
    ) -> Result<ResolvedValueConversion> {
        let dimension = bound_types.dimension();
        let contract = (self.input(subject.id.as_str()).map(|slot| &slot.contract))
            .and_then(|contract| Some((contract, contract.leaf_in(dimension)?)));
        let Some((contract, leaf)) = contract else {
            return Err(internal_error!(
                "the subject '{}' forwarding its alpha reads no value",
                subject.id
            ));
        };
        let (wired, declared) = (
            SlotType::Leaf(subject.wired.clone()),
            SlotType::Leaf(leaf.slot_type.clone()),
        );
        let size_inputs = self.image_size_inputs();
        let to = PlugTo::of_input(
            &declared,
            Some(contract),
            dimension,
            &size_inputs,
            LiftedAlpha::Forwarded,
        );
        // The wire's own end, its domain and options, no offer of a colour reads.
        match plug(PlugEnd::new(&wired), to) {
            // Bridged, it reads its bridge's last scene.
            Plug::Allowed(offer) | Plug::Bridged { offer, .. } => {
                Ok(offer.resolved(offer.applied(chosen).conversion())?.value)
            }
            Plug::Refused(refusal) => Err(refusal_error(
                &wired,
                &declared,
                subject.id.as_str(),
                &refusal,
            )),
        }
    }

    /// The type of its output `output` at a placement binding `bound_types`
    /// ([`Placement::output_types`]).
    pub fn placed_output_type(
        &self,
        output: &OutputSlotContract,
        bound_types: &BoundTypes,
    ) -> Result<SlotType> {
        output_type_where_applied(output, bound_types, &self.applied_inputs(bound_types))
    }

    /// The encoding what its output `output` gives arrives in where it is known before it runs,
    /// at a placement binding `bound_types` (`Arriving::encoding`): for one its code computes, the
    /// encoding of the function it applies by the domain rule where it applies one
    /// (`BoundTypes::applied_encoding`), else the one its code computes it in
    /// (`OutputSlotContract::bound_code_encoding`); else the one it declares it produces. `None`
    /// for one known only as it runs, or produced as an input of its UiNode received it.
    pub fn arriving_encoding(
        &self,
        output: &OutputSlotContract,
        bound_types: &BoundTypes,
    ) -> Result<Option<CodeEncoding>> {
        if let Some(computed) = output.bound_code_encoding(bound_types)? {
            return applied_code_encoding(computed, &self.applied_inputs(bound_types)).map(Some);
        }
        let Some(leaf) = output.leaf_in(bound_types.dimension()) else {
            return Ok(None);
        };
        Ok(leaf.encoding.fixed_encoding().map(CodeEncoding::from))
    }

    /// Its placement while nothing binds it: each slot of the type it
    /// declares.
    pub fn unbound_placement(&self) -> Placement {
        Placement {
            bound_types: BoundTypes::default(),
            output_types: self
                .outputs
                .iter()
                .map(|output| output.contract.slot_type())
                .collect(),
        }
    }
}

/// The user error of a wire into the input `label`, which no wire feeds.
pub fn refused_wire_into_value_only(label: &str) -> Error {
    user_error!("'{label}' takes no wire").fix("set its value in the Inspector")
}

/// The user error of a Table, or a column, wired into the input `label`, which takes one value.
// TODO(Tables) the implicit map: the UiNode applied to every row, each output a column, one value
// per row (`HirForEachRow`, `Placement::rows_read`, `PlugInto::RowsRead`, the editor's double
// wire), deleted while it matched columns by name; restore it from 47ccd16c4, its columns found
// by role then by ranked type as a Filter's predicate's are.
fn rows_into_one_value(label: &str) -> Error {
    user_error!("a Table is wired into '{label}', which takes one value")
        .fix("wire a single value into it")
}

/// The type of `output` at a placement binding `bound_types` where `applied` apply a function
/// wired into them by type: its bound one, or for an output computed by code, what it computes
/// once they apply it ([`placed_output`]).
fn output_type_where_applied(
    output: &OutputSlotContract,
    bound_types: &BoundTypes,
    applied: &[AppliedInput],
) -> Result<SlotType> {
    match output.leaf_in(bound_types.dimension()) {
        Some(leaf) if leaf.carrier() == Carrier::Code && !applied.is_empty() => {
            Ok(SlotType::Leaf(placed_output(&leaf.slot_type, applied)?))
        }
        _ => output.bound_type(bound_types),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        AcceptedEncodings, BundleContract, Encoding, InputSlot, InputSlotContract, LeafType,
        Member, OutputSlot, OutputSlotContract, ProducedEncoding, Table, ValueType,
    };

    fn id(text: &str) -> SlotId {
        SlotId::new(text).unwrap()
    }

    /// The numbers `x` and `y` in, `sum` out.
    fn adding() -> Interface {
        let number = |name: &str| {
            InputSlot::new(InputSlotContract::new(
                id(name),
                LeafType::single(ValueType::Number),
                AcceptedEncodings::only(Encoding::Number),
            ))
        };
        Interface {
            inputs: vec![number("x"), number("y")],
            outputs: vec![OutputSlot::new(OutputSlotContract::new(
                id("sum"),
                LeafType::single(ValueType::Number),
                ProducedEncoding::AtRuntime,
            ))],
        }
    }

    /// What wiring a value of `from` into `adding`'s `x` takes.
    fn plugging_into_x(from: &SlotType) -> PlugInto {
        let x = SlotPath::of_slot(id("x"));
        adding().plug_into(&x, "x", PlugEnd::of_output(from, None), None, |_| None)
    }

    /// A number plugs into `x`; a Table of numbers and a text are refused.
    #[test]
    fn a_wire_plugs_or_is_refused() {
        let number = SlotType::Leaf(LeafType::single(ValueType::Number));
        assert!(matches!(plugging_into_x(&number), PlugInto::Allowed(_)));
        let table = plugging_into_x(&table_of_x());
        assert!(matches!(table, PlugInto::Refused { .. }));
        let text = SlotType::Leaf(LeafType::single(ValueType::Text));
        assert!(matches!(plugging_into_x(&text), PlugInto::Refused { .. }));
    }

    /// A generic input nothing is wired into yet is bound by the wire.
    #[test]
    fn a_wire_binds_a_generic_input() {
        let any_table = BundleContract::<InputSlotContract>::new(vec![], true).unwrap();
        let interface = Interface {
            inputs: vec![InputSlot::new(
                InputSlotContract::bundle(id("table"), any_table).generic(),
            )],
            outputs: Vec::new(),
        };
        let table = SlotPath::of_slot(id("table"));
        let plugged = interface.plug_into(
            &table,
            "table",
            PlugEnd::of_output(&table_of_x(), None),
            None,
            |_| None,
        );
        assert!(matches!(plugged, PlugInto::Allowed(_)));
    }

    fn table_of_x() -> SlotType {
        let x = Member {
            id: id("x"),
            slot_type: SlotType::column_of(ValueType::Number),
            role: None,
        };
        Table::new(vec![x], vec![]).unwrap().slot_type()
    }

    /// A Table, or one of its columns, wired into `x`, which takes one value, is refused as the
    /// user's: no UiNode is applied to every row.
    #[test]
    fn a_table_into_an_input_taking_one_value_is_refused() {
        let x_column = SlotType::column_of(ValueType::Number);
        for wired in [table_of_x(), x_column] {
            let placement = adding().placement(None, |input| match input.as_str() {
                "x" => Some(Arriving::encoding_unknown(wired.clone())),
                _ => None,
            });
            assert_eq!(placement.unwrap_err().kind(), utils::ErrorKind::User);
        }
    }

    /// The placement refuses a wire into an input only a value set on it
    /// feeds, as `plug` does: the editor's check and the compile agree.
    #[test]
    fn a_wire_into_an_input_no_wire_feeds_is_refused() {
        let mut interface = adding();
        interface.inputs[0].contract = interface.inputs[0].contract.clone().value_only();
        let wired = interface.placement(None, |input| match input.as_str() {
            "x" => Some(Arriving::encoding_unknown(SlotType::single(
                ValueType::Number,
            ))),
            _ => None,
        });
        assert!(wired.is_err());
        assert!(interface.placement(None, |_| None).is_ok());
    }

    /// A compile-time input takes no wire either: its value is baked into
    /// the code, which a wire's value, known only as it runs, cannot be.
    #[test]
    fn a_wire_into_a_compile_time_input_is_refused() {
        let mut interface = adding();
        interface.inputs[0].contract.compile_time = true;
        let wired = interface.placement(None, |input| match input.as_str() {
            "x" => Some(Arriving::encoding_unknown(SlotType::single(
                ValueType::Number,
            ))),
            _ => None,
        });
        assert!(wired.is_err());
    }
}
