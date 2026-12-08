//! The type of an input taking a scene as a function: what a Filter calls on each row, a
//! Switcher between two scenes. A scene fits it when a wire would accept it - its parameters
//! wired into the scene's inputs, lifting included, then its outputs of the types returned
//! ([`FunctionSignature::fit`]) - and is compiled into the scene calling it, once per scene it
//! is fed. See `333-Function Inputs and Owned Picks.md`.

use crate::{
    Archetype, Arriving, BoundTypes, Carrier, InputSlotContract, Interface, Member, OutputSlot,
    OutputSlotContract, Placement, Signature, SlotId, SlotType,
};
use serde::{Deserialize, Serialize};
use std::fmt;
use utils::{Result, ResultExt, unsupported_error, user_error};

/// What a scene fed to a function input is called with, and gives.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FunctionSignature {
    /// Called with these inputs, each found among the scene's by its role where it has one,
    /// else by its type, whatever its id: the scene's unroled positional input a wire of the
    /// parameter's type goes into, several such paired in order. Its outputs are found the same
    /// way: a transition's `from`, `to` and `progress` to an image. Inputs of the scene it does
    /// not list keep what they are set to.
    Of(Signature),
    /// Called on each row of the Table the generic input `table` is bound to, each input of
    /// the scene reading the member of the row standing for it, as the implicit map finds one
    /// (`SlotType::row_source_for`): a Filter's predicate. It gives exactly `returns`, in order.
    OnRowsOf {
        table: SlotId,
        returns: Vec<OutputSlotContract>,
    },
}

impl FunctionSignature {
    /// Errs, as the user's, unless `candidate` fits this signature; else gives the index in
    /// `candidate.outputs` of the output its first returned output is (where a wire from the
    /// candidate into the input comes from), and the types the candidate is bound to once
    /// called. `bound_types` are those of the scene owning the input: a Table not bound yet
    /// leaves its row unknown, so any input taking one value may read one of its members.
    pub fn fit(
        &self,
        candidate: &Interface,
        bound_types: &BoundTypes,
    ) -> Result<(usize, BoundTypes)> {
        match self {
            FunctionSignature::Of(signature) => fit_of(signature, candidate),
            FunctionSignature::OnRowsOf { table, returns } => {
                fit_on_rows(candidate, bound_types.type_of(table), returns)
            }
        }
    }

    /// Errors on the first slot breaking a rule a declaration must follow ([`Signature::verify`]).
    pub fn verify(&self) -> Result<()> {
        match self {
            FunctionSignature::Of(signature) => signature.verify(),
            FunctionSignature::OnRowsOf { returns, .. } => Signature {
                inputs: Vec::new(),
                outputs: returns.clone(),
            }
            .verify(),
        }
    }

    /// What it gives, in order.
    pub fn returns(&self) -> &[OutputSlotContract] {
        match self {
            FunctionSignature::Of(signature) => &signature.outputs,
            FunctionSignature::OnRowsOf { returns, .. } => returns,
        }
    }

    /// The archetype its parts make, for a signature listing them.
    pub fn archetype(&self) -> Option<Archetype> {
        match self {
            FunctionSignature::Of(signature) => signature.archetype(),
            FunctionSignature::OnRowsOf { .. } => None,
        }
    }
}

/// [`FunctionSignature::fit`] for [`FunctionSignature::Of`]: `candidate` placed with each
/// parameter wired into the input standing for it, as a wire places it.
fn fit_of(signature: &Signature, candidate: &Interface) -> Result<(usize, BoundTypes)> {
    let wired = signature.wired_into(candidate)?;
    // A parameter arrives in the encoding its signature's code reads it in; a parameter of data
    // in its caller's, known as it runs.
    let placement = candidate.placement(None, |id| {
        let ((_, slot_type), parameter) =
            (wired.iter().zip(&signature.inputs)).find(|((wired, _), _)| wired == id)?;
        Some(Arriving {
            slot_type: slot_type.clone(),
            encoding: parameter.leaf().and_then(|leaf| leaf.code_encoding()),
        })
    })?;
    let mut first = 0;
    let mut taken = Vec::new();
    for (rank, wanted) in signature.outputs.iter().enumerate() {
        let wanted_type = wanted.slot_type();
        let found = match &wanted.role {
            Some(role) => {
                let found = (candidate.outputs.iter())
                    .position(|output| output.contract.role.as_ref() == Some(role));
                if let Some(found) = found {
                    fit_of_output(&candidate.outputs[found], &placement, found, &wanted_type)?;
                }
                found
            }
            None => (candidate.outputs.iter().enumerate()).position(|(index, output)| {
                output.contract.role.is_none()
                    && !taken.contains(&index)
                    && fit_of_output(output, &placement, index, &wanted_type).is_ok()
            }),
        };
        let Some(found) = found else {
            return Err(user_error!("it gives no '{}', a {wanted_type}", wanted.id));
        };
        taken.push(found);
        if rank == 0 {
            first = found;
        }
    }
    Ok((first, placement.bound_types))
}

impl Signature {
    /// The input of `candidate` each of its parameters is wired into, with the parameter's
    /// type, in its order: the input playing its role where it has one, else the first unroled
    /// positional input not taken that takes its type, as it is or lifted, never converted.
    /// Errs, as the user's, on a parameter no input takes.
    pub fn wired_into(&self, candidate: &Interface) -> Result<Vec<(SlotId, SlotType)>> {
        let mut wired: Vec<(SlotId, SlotType)> = Vec::new();
        for parameter in &self.inputs {
            let slot_type = parameter.slot_type();
            let found = match &parameter.role {
                Some(role) => (candidate.inputs.iter())
                    .find(|input| input.contract.role.as_ref() == Some(role)),
                None => (candidate.positional_inputs()).find(|input| {
                    input.contract.role.is_none()
                        && !wired.iter().any(|(wired, _)| *wired == input.contract.id)
                        && takes(candidate, &input.contract, &slot_type)
                }),
            };
            let Some(found) = found else {
                return Err(user_error!("it takes no '{}', a {slot_type}", parameter.id));
            };
            wired.push((found.contract.id.clone(), slot_type));
        }
        Ok(wired)
    }
}

/// `input`, of `candidate`, takes a wire of `slot_type` as it is, a subtype, or lifted: its
/// code applying a function of it.
fn takes(candidate: &Interface, input: &InputSlotContract, slot_type: &SlotType) -> bool {
    // Whether it takes it depends on the types it binds alone, which no encoding changes.
    let placed = candidate.placement(None, |id| {
        (*id == input.id).then(|| Arriving {
            slot_type: slot_type.clone(),
            encoding: None,
        })
    });
    let Ok(placed) = placed else {
        return false;
    };
    let dimension = placed.bound_types.dimension();
    input.applied(slot_type, dimension).is_some()
        || (input.bound_type(&placed.bound_types))
            .is_ok_and(|bound| slot_type.is_subtype_of(&bound))
}

/// [`FunctionSignature::fit`] for [`FunctionSignature::OnRowsOf`], `row` the Table its rows
/// are of, if bound.
fn fit_on_rows(
    candidate: &Interface,
    row: Option<&SlotType>,
    returns: &[OutputSlotContract],
) -> Result<(usize, BoundTypes)> {
    // TODO(Functions) bind a generic candidate's inputs to the members of the row they read.
    if candidate.is_generic() {
        return Err(unsupported_error!(
            "a scene taking any type, as a generic input does, called per row"
        )
        .fix("pick a scene whose inputs each take one type"));
    }
    // TODO(Functions) a scene computing its outputs by code alone (a Brick, a graph of Bricks)
    // has no op to call once per row: lift this once a Brick can be called once per row.
    let is_code = |output: &OutputSlot| output.contract.carrier() == Some(Carrier::Code);
    if candidate.outputs.iter().any(is_code) {
        return Err(unsupported_error!(
            "a scene computed by code alone, as a Brick is, cannot be called on each row yet"
        )
        .fix("pick a scene computing its outputs as data"));
    }
    if candidate.outputs.len() != returns.len() {
        return Err(user_error!(
            "it gives {} outputs, where {} are wanted",
            candidate.outputs.len(),
            returns.len()
        ));
    }
    candidate.verify_reads_rows(row)?;
    let placement = candidate.unbound_placement();
    for (index, (output, wanted)) in candidate.outputs.iter().zip(returns).enumerate() {
        fit_of_output(output, &placement, index, &wanted.slot_type())?;
    }
    Ok((0, placement.bound_types))
}

/// Errs unless `output`, the `index`th of a scene placed at `placement`, gives a subtype of
/// `wanted`.
fn fit_of_output(
    output: &OutputSlot,
    placement: &Placement,
    index: usize,
    wanted: &SlotType,
) -> Result<()> {
    let id = &output.contract.id;
    let Some(given) = placement.output_types.get(index).cloned().flatten() else {
        return Err(user_error!(
            "its output '{id}' gives no value one call can return"
        ));
    };
    if !given.is_subtype_of(wanted) {
        return Err(user_error!(
            "its output '{id}' is a {given}, where a {wanted} is wanted"
        ));
    }
    Ok(())
}

/// `member` reads one value of each row of `row`, a Table, or, while `row` is unknown, takes
/// one value.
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

/// For a user: `(from, to, progress) -> image`, `row of 'table' -> Bool`.
impl fmt::Display for FunctionSignature {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let outputs = |outputs: &[OutputSlotContract]| {
            let types: Vec<String> = (outputs.iter())
                .map(|output| output.slot_type().to_string())
                .collect();
            types.join(", ")
        };
        match self {
            FunctionSignature::Of(signature) => {
                let inputs: Vec<&str> = (signature.inputs.iter())
                    .map(|input| input.id.as_str())
                    .collect();
                write!(
                    formatter,
                    "({}) -> {}",
                    inputs.join(", "),
                    outputs(&signature.outputs)
                )
            }
            FunctionSignature::OnRowsOf { table, returns } => {
                write!(formatter, "row of '{table}' -> {}", outputs(returns))
            }
        }
    }
}

impl Interface {
    /// Errs, as the user's, on an input of a scene called on each row of `row`, a Table, that
    /// reads no value of a row; while `row` is unknown, on one taking more than one value.
    /// Inputs playing an inherited role are no row's: their caller fills them.
    pub fn verify_reads_rows(&self, row: Option<&SlotType>) -> Result<()> {
        for input in self.positional_inputs() {
            let contract = &input.contract;
            verify_reads_a_row(&contract.as_member(contract.slot_type()), row)
                .with_context(|| format!("its input '{}'", contract.id))?;
        }
        Ok(())
    }

    /// Its inputs taking a scene as a function, with the signature each calls it with.
    pub fn function_inputs(&self) -> impl Iterator<Item = (&SlotId, &FunctionSignature)> {
        (self.inputs.iter()).filter_map(|input| {
            (input.contract.function_signature()).map(|signature| (&input.contract.id, signature))
        })
    }

    /// Errors on the first function input called on the rows of what is no generic input.
    pub(crate) fn verify_function_inputs(&self) -> Result<()> {
        for (id, signature) in self.function_inputs() {
            match signature {
                FunctionSignature::OnRowsOf { table, .. } => {
                    if !self
                        .input(table.as_str())
                        .is_some_and(|input| input.contract.is_generic())
                    {
                        return Err(user_error!(
                            "the function `{id}` is called on the rows of `{table}`, which is no generic input"
                        ));
                    }
                }
                FunctionSignature::Of(_) => {}
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
