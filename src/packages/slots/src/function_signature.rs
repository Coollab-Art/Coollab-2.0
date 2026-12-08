//! The type of an input taking a scene as a function: what a Filter calls on each row, a
//! Switcher between two scenes. A scene fits it when a wire would accept it - its parameters
//! wired into the scene's inputs, lifting included, then its outputs of the types returned
//! ([`FunctionSignature::fit`]) - and is compiled into the scene calling it, once per scene it
//! is fed. See `333-Function Inputs and Owned Picks.md`.

use crate::{
    AcceptedEncodings, Archetype, Arriving, BoundTypes, Carrier, Form, InputSlotContract,
    Interface, Member, OutputSlot, OutputSlotContract, Placement, Signature, SlotId, SlotType,
    Table,
};
use serde::{Deserialize, Serialize};
use std::fmt;
use utils::{Result, ResultExt, unsupported_error, user_error};

/// What a scene fed to a function input is called with, and gives.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FunctionSignature {
    /// Called with these inputs, each passed into the scene's input playing its role, else of its
    /// name, else taking its type ([`Signature::arguments_in`]). Its outputs are found by role,
    /// else by type: a transition's `from`, `to` and `progress` to an image. Inputs of the scene
    /// it does not list keep what they are set to.
    Of(Signature),
    /// Called on each row of the Table the generic input `table` is bound to, each input of
    /// the scene reading the column of the row playing its role, else of its name: a Filter's
    /// predicate. It gives exactly `returns`, in order.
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
    let wired = (signature.arguments_in(candidate)).map_err(|blocked| blocked.error())?;
    // A parameter arrives in the encoding its signature's code reads it in; a parameter of data
    // in its caller's, known as it runs.
    let placement = candidate.placement(None, |id| {
        let ((_, slot_type), parameter) =
            (wired.iter().zip(&signature.inputs)).find(|((wired, _), _)| wired == id)?;
        Some(Arriving {
            slot_type: slot_type.clone(),
            encoding: parameter.leaf().and_then(|leaf| leaf.code_encoding),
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
    match row.and_then(SlotType::as_table) {
        Some(table) => verify_reads_columns(candidate, &table)?,
        None => candidate.verify_reads_rows(row)?,
    }
    let placement = candidate.unbound_placement();
    for (index, (output, wanted)) in candidate.outputs.iter().zip(returns).enumerate() {
        fit_of_output(output, &placement, index, &wanted.slot_type())?;
    }
    Ok((0, placement.bound_types))
}

/// Errs, as the user's, unless each positional input of `candidate` reads a column of `table`,
/// matched by the rule a function input's arguments are ([`Signature::arguments_in`]), by role
/// and by name alone: a row's columns are named, never ordered. A column read by no input is
/// left unread.
fn verify_reads_columns(candidate: &Interface, table: &Table) -> Result<()> {
    // TODO(Functions) the per-row call reads its columns by `SlotType::row_source_for`, which
    // never matches an input playing a role by its name: read them through this rule.
    let columns: Vec<InputSlotContract> = (table.columns())
        .filter_map(|column| {
            let element = column.slot_type.column_type()?.clone().in_form(Form::Value);
            let parameter =
                InputSlotContract::new(column.id.clone(), element, AcceptedEncodings::Any);
            Some(match &column.role {
                Some(role) => parameter.with_role(role.clone()),
                None => parameter,
            })
        })
        .collect();
    let matched = matched_inputs(&columns, candidate, Matching::ByRoleAndName)
        .map_err(|blocked| blocked.error())?;
    let read: Vec<&SlotId> = (matched.iter().flatten())
        .map(|input| &input.contract.id)
        .collect();
    match (candidate.positional_inputs()).find(|input| !read.contains(&&input.contract.id)) {
        Some(unread) => Err(user_error!(
            "its input '{}' reads no column of the rows",
            unread.contract.id
        )
        .fix("rename it after a column of the Table")),
        None => Ok(()),
    }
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

mod arguments;
pub use arguments::*;

#[cfg(test)]
mod tests;
