//! An input taking a function: a scene the scene declaring it calls - a
//! Filter its predicate on each row, a Switcher its transition. Functions
//! are not values on wires yet, so one is picked among the scenes whose
//! interface fits the slot's [`FunctionConstraint`], when the UiNode is
//! placed: the pick is bound as a generic input's type is
//! ([`BoundTypes`]), a compiled scene is compiled once per pick, and
//! picking another recompiles. A wire carrying a function will feed the
//! same slot. See `262-Function Slots.md`.

use crate::interface::shown_label;
use crate::{
    Archetype, BoundTypes, Carrier, Interface, LeafType, Member, OutputSlot, SlotId, SlotType,
};
use std::borrow::Cow;
use utils::{Result, ResultExt, unsupported_error, user_error};

/// An input taking a function, which a scene picked for it is
/// ([`FunctionConstraint::fit`]).
#[derive(Clone, PartialEq, Debug)]
pub struct FunctionSlot {
    pub id: SlotId,
    pub constraint: FunctionConstraint,
    pub label: Option<String>,
    pub description: Option<String>,
}

/// What a function picked for a [`FunctionSlot`] takes and gives.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum FunctionConstraint {
    /// Called on each row of the Table the generic input `table` is bound
    /// to: it takes some of the row's members, each found as the implicit
    /// map finds a column (`SlotType::row_source_for`: by its role when it
    /// has one, else by its id, one value of the type the column holds), and gives exactly
    /// `gives`, in order - a Filter's predicate gives one Bool.
    OnRow { table: SlotId, gives: Vec<LeafType> },
    /// Plays every part of `archetype`: a Switcher's transition.
    Archetype(Archetype),
}

/// How closely a scene fitting a [`FunctionConstraint`] fits it, closest
/// first: a list of the scenes fitting a slot puts the exact ones first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum FunctionFit {
    /// Each output of the ValueType asked.
    Exact,
    /// An output of a subtype of the one asked, for one at least: a Bool
    /// where a number is asked.
    Subtype,
}

impl FunctionSlot {
    pub fn new(id: SlotId, constraint: FunctionConstraint) -> Self {
        Self {
            id,
            constraint,
            label: None,
            description: None,
        }
    }

    pub fn label(&self) -> Cow<'_, str> {
        shown_label(self.label.as_deref(), &self.id)
    }
}

impl FunctionConstraint {
    /// How closely `candidate`, the interface of a scene picked for a slot
    /// of this constraint, fits it, at a placement binding the slot's scene
    /// `bound_types`; errs, as the user's, when it does not. A Table not
    /// bound yet leaves its row unknown: any input taking one value may read
    /// one of its members. Inputs playing an inherited role are no row's:
    /// their caller fills them.
    pub fn fit(&self, candidate: &Interface, bound_types: &BoundTypes) -> Result<FunctionFit> {
        if candidate.is_generic() {
            return Err(unsupported_error!(
                "a picked scene taking any type, as a generic input does"
            )
            .fix("pick a scene whose inputs each take one type"));
        }
        if !candidate.functions.is_empty() {
            return Err(
                unsupported_error!("a picked scene calling a function of its own")
                    .fix("pick a scene with no function slot"),
            );
        }
        // TODO(Compiler) A scene computing its outputs by code (a Brick) gives functions, where a
        // function slot reads each output as data, row by row or as the part it plays: picking
        // one wants its outputs computed where the slot reads them.
        let is_code = |output: &OutputSlot| output.contract.carrier() == Some(Carrier::Code);
        if candidate.outputs.iter().any(is_code) {
            return Err(
                unsupported_error!("a picked scene computed by code, as a Brick is")
                    .fix("pick a scene computing its outputs as data"),
            );
        }
        match self {
            FunctionConstraint::OnRow { table, gives } => {
                let fit = fit_of_outputs(candidate, gives)?;
                candidate.verify_reads_rows(bound_types.type_of(table))?;
                Ok(fit)
            }
            FunctionConstraint::Archetype(archetype) => {
                if candidate.archetype() == Some(*archetype) {
                    Ok(FunctionFit::Exact)
                } else {
                    Err(user_error!("it is no {archetype:?}").fix(format!(
                        "pick a scene playing every part of a {archetype:?}"
                    )))
                }
            }
        }
    }
}

/// How closely `candidate`'s outputs, exactly `gives` in order, each of a
/// subtype of the one wanted, fit them; errs when they don't.
fn fit_of_outputs(candidate: &Interface, gives: &[LeafType]) -> Result<FunctionFit> {
    let mut fit = FunctionFit::Exact;
    if candidate.outputs.len() != gives.len() {
        return Err(user_error!(
            "it gives {} outputs, where {} are wanted",
            candidate.outputs.len(),
            gives.len()
        ));
    }
    for (output, wanted) in candidate.outputs.iter().zip(gives) {
        let given = output.contract.slot_type();
        let wanted = SlotType::Leaf(wanted.clone());
        if !given.is_subtype_of(&wanted) {
            return Err(user_error!(
                "its output '{}' is a {given}, where a {wanted} is wanted",
                output.contract.id
            ));
        }
        if given.single_value_type() != wanted.single_value_type() {
            fit = FunctionFit::Subtype;
        }
    }
    Ok(fit)
}

/// `member` reads one value of each row of `row`, a Table, or, while `row`
/// is unknown, takes one value.
fn verify_reads_a_row(member: &Member, row: Option<&SlotType>) -> Result<()> {
    let reads = match row {
        Some(table) => table.row_source_for(member)?.is_some(),
        None => member.slot_type.single_value_type().is_some(),
    };
    if reads {
        Ok(())
    } else {
        Err(user_error!(
            "it takes a {}, which is not one value of a row",
            member.slot_type
        ))
    }
}

impl Interface {
    /// Errs, as the user's, on an input of a scene called on each row of
    /// `row`, a Table, that reads no value of a row; while `row` is unknown,
    /// on one taking more than one value. Inputs playing an inherited role
    /// are no row's: their caller fills them.
    pub fn verify_reads_rows(&self, row: Option<&SlotType>) -> Result<()> {
        for input in self.positional_inputs() {
            let contract = &input.contract;
            verify_reads_a_row(&contract.as_member(contract.slot_type()), row)
                .with_context(|| format!("its input '{}'", contract.id))?;
        }
        Ok(())
    }

    /// Its function slot `id`.
    pub fn function_slot(&self, id: &SlotId) -> Option<&FunctionSlot> {
        self.functions.iter().find(|function| &function.id == id)
    }

    /// Errors on the first function slot sharing an id with another slot, or
    /// called on the rows of what is no generic input.
    pub(crate) fn verify_function_slots(&self) -> Result<()> {
        let mut ids: Vec<&SlotId> = self
            .inputs
            .iter()
            .map(|input| &input.contract.id)
            .chain(self.outputs.iter().map(|output| &output.contract.id))
            .collect();
        for function in &self.functions {
            if ids.contains(&&function.id) {
                return Err(user_error!("two slots have the id `{}`", function.id)
                    .fix("rename one of them"));
            }
            ids.push(&function.id);
            match &function.constraint {
                FunctionConstraint::OnRow { table, .. } => {
                    if !self
                        .input(table.as_str())
                        .is_some_and(|input| input.contract.is_generic())
                    {
                        return Err(user_error!(
                            "the function `{}` is called on the rows of `{table}`, which is no generic input",
                            function.id
                        ));
                    }
                }
                FunctionConstraint::Archetype(_) => {}
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        AcceptedEncodings, ArchetypePart, BundleContract, Dimension, Encoding, InputSlot,
        InputSlotContract, OutputSlot, OutputSlotContract, ProducedEncoding, Role, Table,
        ValueType,
    };

    fn id(text: &str) -> SlotId {
        SlotId::new(text).unwrap()
    }

    fn input(name: &str, value_type: ValueType) -> InputSlot {
        InputSlot::new(InputSlotContract::new(
            id(name),
            LeafType::single(value_type),
            AcceptedEncodings::only(Encoding::Number),
        ))
    }

    fn output(name: &str, leaf: LeafType) -> OutputSlot {
        OutputSlot::new(OutputSlotContract::new(
            id(name),
            leaf,
            ProducedEncoding::AtRuntime,
        ))
    }

    /// Takes `inputs`, numbers, and gives one Bool.
    fn predicate(inputs: &[&str]) -> Interface {
        Interface {
            inputs: inputs
                .iter()
                .map(|name| input(name, ValueType::Number))
                .collect(),
            outputs: vec![output("passes", LeafType::single(ValueType::Bool))],
            functions: Vec::new(),
        }
    }

    /// A Filter's predicate: one Bool from a row of `table`.
    fn on_row() -> FunctionConstraint {
        FunctionConstraint::OnRow {
            table: id("table"),
            gives: vec![LeafType::single(ValueType::Bool)],
        }
    }

    /// `table` bound to a Table of the numbers `size` and `weight`.
    fn bound_to_sizes_and_weights() -> BoundTypes {
        let column = |name: &str| Member {
            id: id(name),
            slot_type: SlotType::column_of(ValueType::Number),
            role: None,
        };
        let table =
            SlotType::bundle(Table::new(vec![column("size"), column("weight")], vec![]).unwrap());
        let filter = filter();
        filter.bind(None, |_| Some(table.clone())).unwrap()
    }

    /// A Filter: any Table, its predicate on each row.
    fn filter() -> Interface {
        let any_table =
            InputSlotContract::bundle(id("table"), BundleContract::new(Vec::new(), true).unwrap())
                .generic();
        let kept = OutputSlotContract::same_as(id("kept"), &any_table);
        Interface {
            inputs: vec![InputSlot::new(any_table)],
            outputs: vec![OutputSlot::new(kept)],
            functions: vec![FunctionSlot::new(id("predicate"), on_row())],
        }
    }

    #[test]
    fn a_function_reading_some_members_of_the_row_fits() {
        let bound_types = bound_to_sizes_and_weights();
        on_row().fit(&predicate(&["weight"]), &bound_types).unwrap();
        on_row()
            .fit(&predicate(&["size", "weight"]), &bound_types)
            .unwrap();
    }

    #[test]
    fn a_function_reading_a_member_the_row_lacks_does_not_fit() {
        let bound_types = bound_to_sizes_and_weights();
        let missing = on_row().fit(&predicate(&["size", "colour"]), &bound_types);
        assert_eq!(missing.unwrap_err().kind(), utils::ErrorKind::User);
        // A member of the right name but of another type does not either.
        let mut text = predicate(&[]);
        text.inputs.push(input("size", ValueType::Text));
        assert!(on_row().fit(&text, &bound_types).is_err());
    }

    /// A function giving a Bool where a number is asked fits, behind one
    /// giving a number.
    #[test]
    fn a_function_giving_a_subtype_fits_less_closely() {
        let bound_types = bound_to_sizes_and_weights();
        let gives_a_number = FunctionConstraint::OnRow {
            table: id("table"),
            gives: vec![LeafType::single(ValueType::Number)],
        };
        let mut number = predicate(&["size"]);
        number.outputs = vec![output("doubled", LeafType::single(ValueType::Number))];
        let fit = |candidate: &Interface| gives_a_number.fit(candidate, &bound_types).unwrap();
        assert_eq!(fit(&number), FunctionFit::Exact);
        assert_eq!(fit(&predicate(&["size"])), FunctionFit::Subtype);
        assert!(FunctionFit::Exact < FunctionFit::Subtype);
    }

    #[test]
    fn a_function_giving_another_type_does_not_fit() {
        let bound_types = bound_to_sizes_and_weights();
        let mut number = predicate(&["size"]);
        number.outputs = vec![output("passes", LeafType::single(ValueType::Number))];
        assert!(on_row().fit(&number, &bound_types).is_err());
        let mut two = predicate(&["size"]);
        two.outputs
            .push(output("also", LeafType::single(ValueType::Bool)));
        assert!(on_row().fit(&two, &bound_types).is_err());
    }

    /// A Brick gives functions, which a function slot does not read: it fits none, whatever it
    /// reads and gives.
    #[test]
    fn a_function_computed_by_code_does_not_fit() {
        let mut brick = predicate(&["size"]);
        let output = &mut brick.outputs[0].contract;
        let leaf = output.leaf_in(Dimension::Two).unwrap().slot_type.clone();
        *output = OutputSlotContract::computed_by_code(output.id.clone(), leaf, Encoding::Bool);
        let fit = on_row().fit(&brick, &bound_to_sizes_and_weights());
        assert_eq!(fit.unwrap_err().kind(), utils::ErrorKind::Unsupported);
    }

    /// Before a Table is wired, its row is unknown: any function reading
    /// single values fits, one taking a whole image does not.
    #[test]
    fn an_unbound_row_takes_any_single_value() {
        let unbound = BoundTypes::default();
        on_row().fit(&predicate(&["anything"]), &unbound).unwrap();
        let mut image = predicate(&[]);
        image.inputs.push(InputSlot::new(InputSlotContract::new(
            id("image"),
            LeafType::RADIANCE_IMAGE,
            AcceptedEncodings::only(Encoding::SRGB_STRAIGHT_IN_RANGE),
        )));
        assert!(on_row().fit(&image, &unbound).is_err());
    }

    #[test]
    fn a_transition_fits_only_a_transition() {
        let part = |slot: InputSlot, part: ArchetypePart| InputSlot {
            contract: slot.contract.with_role(Role::Archetype(part)),
            ..slot
        };
        let image_input = |name: &str| {
            InputSlot::new(InputSlotContract::new(
                id(name),
                LeafType::RADIANCE_IMAGE,
                AcceptedEncodings::only(Encoding::SRGB_STRAIGHT_IN_RANGE),
            ))
        };
        let modifier = Interface {
            inputs: vec![part(image_input("from"), ArchetypePart::ModifierInput)],
            outputs: vec![OutputSlot::new(
                OutputSlotContract::new(
                    id("image"),
                    LeafType::RADIANCE_IMAGE,
                    ProducedEncoding::AtRuntime,
                )
                .with_role(Role::Archetype(ArchetypePart::ModifierOutput)),
            )],
            functions: Vec::new(),
        };
        let transition = Interface {
            inputs: vec![
                part(image_input("from"), ArchetypePart::TransitionFrom),
                part(image_input("to"), ArchetypePart::TransitionTo),
                part(
                    input("progress", ValueType::Number),
                    ArchetypePart::TransitionProgress,
                ),
            ],
            outputs: vec![OutputSlot::new(
                OutputSlotContract::new(
                    id("image"),
                    LeafType::RADIANCE_IMAGE,
                    ProducedEncoding::AtRuntime,
                )
                .with_role(Role::Archetype(ArchetypePart::TransitionOutput)),
            )],
            functions: Vec::new(),
        };
        let constraint = FunctionConstraint::Archetype(Archetype::Transition);
        let unbound = BoundTypes::default();
        constraint.fit(&transition, &unbound).unwrap();
        assert!(constraint.fit(&modifier, &unbound).is_err());
    }

    #[test]
    fn a_function_slot_is_called_on_the_rows_of_a_generic_input() {
        filter().verify().unwrap();
        let mut not_generic = filter();
        not_generic.functions = vec![FunctionSlot::new(
            id("predicate"),
            FunctionConstraint::OnRow {
                table: id("kept"),
                gives: Vec::new(),
            },
        )];
        assert!(not_generic.verify().is_err());
        let mut same_id = filter();
        same_id.functions = vec![FunctionSlot::new(id("table"), on_row())];
        assert!(same_id.verify().is_err());
    }
}
