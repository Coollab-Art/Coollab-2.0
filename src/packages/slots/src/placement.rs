//! What placing a scene makes of its interface, from the types wired into its
//! inputs: the one rule the compile builds a placement by, and the editor
//! draws its pins by, so the two cannot disagree. See
//! `260-Generic Interfaces.md`.

use crate::{BoundTypes, Interface, RowSource, SlotId, SlotType};
use std::collections::BTreeMap;
use utils::{Error, Result, ResultExt, user_error};

/// A scene's interface at one placement: its generic inputs bound, the
/// inputs reading one row at a time of what is wired into them, and the type
/// each output gives there.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Placement {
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

impl Placement {
    /// Whether the scene is applied to every row.
    pub fn is_per_row(&self) -> bool {
        !self.rows_read.is_empty()
    }
}

impl Interface {
    /// Its placement where `wired` gives the type of what is wired whole
    /// into each input. Errs as the user's on a wire into an input no wire
    /// feeds ([`crate::InputSlotContract::takes_a_wire`]), a generic input it cannot
    /// bind (`Self::bind`), or an input reading rows of a Table with no
    /// column for it (`SlotType::row_source_for`).
    pub fn placement(&self, wired: impl Fn(&SlotId) -> Option<SlotType>) -> Result<Placement> {
        let bound_types = self.bind(&wired)?;
        let mut rows_read = BTreeMap::new();
        for input in self.positional_inputs() {
            let contract = &input.contract;
            let Some(wired) = wired(&contract.id) else {
                continue;
            };
            if !contract.takes_a_wire() {
                return Err(refused_wire_into_value_only(input.label()));
            }
            let member = contract.as_member(contract.bound_type(&bound_types)?);
            let source = wired
                .row_source_for(&member)
                .with_context(|| format!("the wire into '{}'", contract.id))?;
            if let Some(source) = source {
                rows_read.insert(contract.id.clone(), RowRead { wired, source });
            }
        }
        let output_types = self
            .outputs
            .iter()
            .map(|output| {
                let bound = output.contract.bound_type(&bound_types)?;
                Ok(match rows_read.is_empty() {
                    true => Some(bound),
                    false => bound
                        .gathered_into_column(&output.contract.id)
                        .ok()
                        .map(SlotType::Simple),
                })
            })
            .collect::<Result<_>>()?;
        Ok(Placement {
            bound_types,
            rows_read,
            output_types,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Accepts, Encoding, FloatWidth, InputSlot, InputSlotContract, Member, OutputSlot,
        OutputSlotContract, Produces, Shape, SimpleType, Table, TypeKind,
    };

    fn id(text: &str) -> SlotId {
        SlotId::new(text).unwrap()
    }

    /// The numbers `x` and `y` in, `sum` out.
    fn adding() -> Interface {
        let number = |name: &str| {
            InputSlot::new(InputSlotContract::new(
                id(name),
                SimpleType::single(TypeKind::Number),
                Accepts::only(Encoding::Number(FloatWidth::F64)),
            ))
        };
        Interface {
            inputs: vec![number("x"), number("y")],
            outputs: vec![OutputSlot::new(OutputSlotContract::new(
                id("sum"),
                SimpleType::single(TypeKind::Number),
                Produces::AtRuntime,
            ))],
            functions: Vec::new(),
        }
    }

    fn table_of_x() -> SlotType {
        let x = Member {
            id: id("x"),
            slot_type: SlotType::column_of(TypeKind::Number),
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
            .placement(|input| match input.as_str() {
                "x" => Some(table_of_x()),
                _ => Some(SlotType::single(TypeKind::Number)),
            })
            .unwrap();
        assert!(placement.is_per_row());
        assert_eq!(placement.rows_read.keys().collect::<Vec<_>>(), [&id("x")]);
        assert_eq!(
            placement.output_types,
            [Some(SlotType::Simple(
                SimpleType::single(TypeKind::Number).in_shape(Shape::Buffer)
            ))]
        );
    }

    #[test]
    fn single_values_keep_each_output_single() {
        let placement = adding()
            .placement(|_| Some(SlotType::single(TypeKind::Number)))
            .unwrap();
        assert!(!placement.is_per_row());
        assert_eq!(
            placement.output_types,
            [Some(SlotType::single(TypeKind::Number))]
        );
    }

    /// Applied to every row, an image output would be a column of images:
    /// it gives none, the input still reading rows.
    #[test]
    fn an_image_output_applied_per_row_gives_no_column() {
        let mut interface = adding();
        interface.outputs = vec![OutputSlot::new(OutputSlotContract::new(
            id("image"),
            SimpleType::RADIANCE_IMAGE,
            Produces::AtRuntime,
        ))];
        let placement = interface
            .placement(|input| (input.as_str() == "x").then(table_of_x))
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
        let wired = interface.placement(|input| match input.as_str() {
            "x" => Some(SlotType::single(TypeKind::Number)),
            _ => None,
        });
        assert!(wired.is_err());
        assert!(interface.placement(|_| None).is_ok());
    }

    /// A compile-time input takes no wire either: its value is baked into
    /// the code, which a wire's value, known only as it runs, cannot be.
    #[test]
    fn a_wire_into_a_compile_time_input_is_refused() {
        let mut interface = adding();
        interface.inputs[0].contract.compile_time = true;
        let wired = interface.placement(|input| match input.as_str() {
            "x" => Some(SlotType::single(TypeKind::Number)),
            _ => None,
        });
        assert!(wired.is_err());
    }
}
