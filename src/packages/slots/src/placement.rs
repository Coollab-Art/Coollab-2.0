//! What placing a scene makes of its interface, from the types wired into its
//! inputs: the one rule the compile builds a placement by, and the editor
//! draws its pins by, so the two cannot disagree. See
//! `260-Generic Interfaces.md`.

use crate::{
    Application, AppliedInput, Arriving, BoundTypes, Carrier, CodeEncoding, Dimension, Interface,
    Offer, OutputSlotContract, Plug, PlugEnd, PlugTo, ProducedEncoding, QuickFix, RowSource,
    SlotId, SlotPath, SlotType, placed_output, plug, refusal_error,
};
use std::collections::BTreeMap;
use utils::{Error, OptionExt, Result, ResultExt, internal_error, user_error};

/// A scene's interface at one placement: its generic inputs bound, the
/// inputs reading one row at a time of what is wired into them, and the type
/// each output gives there.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Placement {
    /// Its generic inputs bound, and the inputs whose code applies a function wired into it by
    /// type (lifted, or by the domain rule) bound to that function's type.
    pub bound_types: BoundTypes,
    /// The inputs reading one row at a time of the Table, or the column,
    /// wired into them: the scene is applied to every row (an implicit map).
    pub rows_read: BTreeMap<SlotId, RowRead>,
    /// Each output's type, in order: its bound one, or while applied to
    /// every row the column of it, one value per row - `None` for an output
    /// no column holds (`SlotType::gathered_into_column`: an image), which
    /// the compile refuses.
    pub output_types: Vec<Option<SlotType>>,
}

/// An input reading one row at a time of what is wired into it.
#[derive(Clone, PartialEq, Debug)]
pub struct RowRead {
    /// What is wired into it: a Table, or a column.
    pub wired: SlotType,
    pub source: RowSource,
}

/// What wiring an output into an input of an interface takes
/// ([`Interface::plug_into`]).
#[derive(Clone, Debug)]
pub enum PlugInto {
    /// Through what the offer offers, each part at its default unless the
    /// wire chooses another; nothing when the two types are the same.
    Allowed(Offer),
    /// The scene is applied to every row of what the wire carries (an
    /// implicit map).
    RowsRead,
    /// It does not plug: why, and the scenes that could bridge it.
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

impl Placement {
    /// Whether the scene is applied to every row.
    pub fn is_per_row(&self) -> bool {
        !self.rows_read.is_empty()
    }
}

impl Interface {
    /// What wiring `from` into `input`, labelled `label`, takes: the type
    /// `input` has once the scene is placed with the wire, in the dimension `placed_in` where the
    /// scene placing it has one ([`Self::placement`]) - its other inputs
    /// as `arriving` says, a generic one nothing is wired into at the type it
    /// declares - then [`plug`] between the two ends.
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
                return Some(Arriving {
                    slot_type: from.slot_type.clone(),
                    encoding: None,
                });
            }
            let contract = &self.input(slot.as_str())?.contract;
            arriving(slot).or_else(|| {
                (contract.is_generic()).then(|| Arriving {
                    slot_type: contract.slot_type(),
                    encoding: None,
                })
            })
        });
        let placement = match placement {
            Ok(placement) => placement,
            Err(error) => return PlugInto::refused(error),
        };
        if wired_whole && placement.rows_read.contains_key(&input.slot) {
            return PlugInto::RowsRead;
        }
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
        let to = PlugTo::of_input(&to_type, self.input_contract_at(input), &size_inputs);
        match plug(from, to) {
            Plug::Allowed(offer) => PlugInto::Allowed(offer),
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
    /// bind (`Self::bind`), or an input reading rows of a Table with no column for it
    /// (`SlotType::row_source_for`).
    pub fn placement(
        &self,
        placed_in: Option<Dimension>,
        arriving: impl Fn(&SlotId) -> Option<Arriving>,
    ) -> Result<Placement> {
        let mut bound_types = self.bind(placed_in, &arriving)?;
        let mut rows_read = BTreeMap::new();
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
            let member = contract.as_member(contract.bound_type(&bound_types)?);
            let source = wired
                .row_source_for(&member)
                .with_context(|| format!("the wire into '{}'", contract.id))?;
            if let Some(source) = source {
                rows_read.insert(contract.id.clone(), RowRead { wired, source });
            }
        }
        bound_types.applied_encodings = self.applied_encodings(&bound_types, &arriving)?;
        let output_types = self
            .outputs
            .iter()
            .map(|output| {
                let bound = output_type_where_applied(&output.contract, &bound_types, &applied)?;
                Ok(if rows_read.is_empty() {
                    Some(bound)
                } else {
                    bound
                        .gathered_into_column(&output.contract.id)
                        .ok()
                        .map(SlotType::Leaf)
                })
            })
            .collect::<Result<_>>()?;
        Ok(Placement {
            bound_types,
            rows_read,
            output_types,
        })
    }

    /// The type of its output `output` at a placement binding `bound_types`
    /// ([`Placement::output_types`], before any row is read).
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
            let applied = self.applied_inputs(bound_types);
            let Some(domain) =
                (applied.iter()).find(|input| input.application == Application::ByDomainRule)
            else {
                return Ok(Some(computed));
            };
            return (domain.wired_encoding.map(Some)).with_internal_context(|| {
                format!("`{}` applies a function of no known encoding", domain.id)
            });
        }
        let Some(leaf) = output.leaf_in(bound_types.dimension()) else {
            return Ok(None);
        };
        Ok(match &leaf.encoding {
            ProducedEncoding::Fixed(held) => Some(held.encoding().into()),
            _ => None,
        })
    }

    /// Its placement while nothing binds it: each slot of the type it
    /// declares, no input reading rows.
    pub fn unbound_placement(&self) -> Placement {
        Placement {
            bound_types: BoundTypes::default(),
            rows_read: BTreeMap::new(),
            output_types: self
                .outputs
                .iter()
                .map(|output| Some(output.contract.slot_type()))
                .collect(),
        }
    }
}

/// The user error of a wire into the input `label`, which no wire feeds.
pub fn refused_wire_into_value_only(label: &str) -> Error {
    user_error!("'{label}' takes no wire").fix("set its value in the Inspector")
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

    /// A number plugs into `x`, a Table of numbers is read a row at a time,
    /// a text is refused.
    #[test]
    fn a_wire_plugs_reads_rows_or_is_refused() {
        let number = SlotType::Leaf(LeafType::single(ValueType::Number));
        assert!(matches!(plugging_into_x(&number), PlugInto::Allowed(_)));
        assert!(matches!(plugging_into_x(&table_of_x()), PlugInto::RowsRead));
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

    /// A Table wired into `x` reads its rows; `y`, wired a single value,
    /// gives it to every row; the output is a column.
    #[test]
    fn a_table_into_an_input_taking_one_value_applies_it_per_row() {
        let interface = adding();
        let placement = interface
            .placement(None, |input| match input.as_str() {
                "x" => Some(Arriving::encoding_unknown(table_of_x())),
                _ => Some(Arriving::encoding_unknown(SlotType::single(
                    ValueType::Number,
                ))),
            })
            .unwrap();
        assert!(placement.is_per_row());
        assert_eq!(placement.rows_read.keys().collect::<Vec<_>>(), [&id("x")]);
        assert_eq!(
            placement.output_types,
            [Some(SlotType::Leaf(LeafType::list(ValueType::Number)))]
        );
    }

    #[test]
    fn single_values_keep_each_output_single() {
        let placement = adding()
            .placement(None, |_| {
                Some(Arriving::encoding_unknown(SlotType::single(
                    ValueType::Number,
                )))
            })
            .unwrap();
        assert!(!placement.is_per_row());
        assert_eq!(
            placement.output_types,
            [Some(SlotType::single(ValueType::Number))]
        );
    }

    /// Applied to every row, an image output would be a column of images:
    /// it gives none, the input still reading rows.
    #[test]
    fn an_image_output_applied_per_row_gives_no_column() {
        let mut interface = adding();
        interface.outputs = vec![OutputSlot::new(OutputSlotContract::new(
            id("image"),
            LeafType::RADIANCE_IMAGE,
            ProducedEncoding::AtRuntime,
        ))];
        let placement = interface
            .placement(None, |input| {
                (input.as_str() == "x").then(|| Arriving::encoding_unknown(table_of_x()))
            })
            .unwrap();
        assert!(placement.is_per_row());
        assert_eq!(placement.output_types, [None]);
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
