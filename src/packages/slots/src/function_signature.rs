//! The type of an input taking a scene as a function: what a Filter calls on each row, a
//! Switcher between two scenes. A scene fits it when a wire would accept it - its parameters
//! wired into the scene's inputs, lifting included, then its outputs of the types returned
//! ([`FunctionSignature::fit`]) - and is compiled into the scene calling it, once per scene it
//! is fed. See `333-Function Inputs and Owned Picks.md`.

use crate::{
    BoundTypes, Carrier, Interface, Member, OutputSlot, OutputSlotContract, Placement, Signature,
    SlotId, SlotType,
};
use serde::{Deserialize, Serialize};
use std::fmt;
use utils::{Result, ResultExt, unsupported_error, user_error};

/// What a scene fed to a function input is called with, and gives.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FunctionSignature {
    /// Called with these inputs, each found among the scene's by its role where it has one,
    /// else by its id; its outputs found the same way: a transition's `from`, `to` and
    /// `progress` to an image. Inputs of the scene it does not list keep what they are set to.
    Of(Signature),
    /// Called on each row of the Table the generic input `table` is bound to, each input of
    /// the scene reading the member of the row standing for it, as the implicit map finds one
    /// (`SlotType::row_source_for`): a Filter's predicate. It gives exactly `returns`, in order.
    OnRowsOf {
        table: SlotId,
        returns: Vec<OutputSlotContract>,
    },
}

/// How closely a scene fitting a [`FunctionSignature`] fits it, closest first: a list of the
/// scenes fitting an input puts the exact ones first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum FunctionFit {
    /// Each output of the type asked.
    Exact,
    /// An output of a subtype of the one asked, for one at least: a Bool where a number is
    /// asked.
    Subtype,
}

impl FunctionSignature {
    /// How closely `candidate`, the interface of a scene fed to an input of this signature,
    /// fits it, at a placement binding the input's scene `bound_types`, with the types the
    /// candidate is bound to once called: what a scene calling it compiles it for. Errs, as the
    /// user's, when it does not fit. A Table not bound yet leaves its row unknown: any input
    /// taking one value may read one of its members.
    pub fn fit(
        &self,
        candidate: &Interface,
        bound_types: &BoundTypes,
    ) -> Result<(FunctionFit, BoundTypes)> {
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
    pub fn archetype(&self) -> Option<crate::Archetype> {
        match self {
            FunctionSignature::Of(signature) => signature.archetype(),
            FunctionSignature::OnRowsOf { .. } => None,
        }
    }
}

/// [`FunctionSignature::fit`] for [`FunctionSignature::Of`]: `candidate` placed with each
/// parameter wired into the input standing for it, as a wire places it.
fn fit_of(signature: &Signature, candidate: &Interface) -> Result<(FunctionFit, BoundTypes)> {
    let mut wired = Vec::new();
    for parameter in &signature.inputs {
        let found = (candidate.inputs.iter()).find(|input| match &parameter.role {
            Some(role) => input.contract.role.as_ref() == Some(role),
            None => input.contract.id == parameter.id,
        });
        let Some(found) = found else {
            return Err(user_error!("it takes no '{}'", parameter.id));
        };
        wired.push((found.contract.id.clone(), parameter.slot_type()));
    }
    let placement = candidate.placement(None, |id| {
        (wired.iter())
            .find(|(wired, _)| wired == id)
            .map(|(_, slot_type)| slot_type.clone())
    })?;
    let mut fit = FunctionFit::Exact;
    for (index, wanted) in signature.outputs.iter().enumerate() {
        let found = match &wanted.role {
            Some(role) => (candidate.outputs.iter())
                .position(|output| output.contract.role.as_ref() == Some(role)),
            None => (index < candidate.outputs.len()).then_some(index),
        };
        let Some(found) = found else {
            return Err(user_error!("it gives no '{}'", wanted.id));
        };
        fit = fit.max(fit_of_output(
            &candidate.outputs[found],
            &placement,
            found,
            &wanted.slot_type(),
        )?);
    }
    Ok((fit, placement.bound_types))
}

/// [`FunctionSignature::fit`] for [`FunctionSignature::OnRowsOf`], `row` the Table its rows
/// are of, if bound.
fn fit_on_rows(
    candidate: &Interface,
    row: Option<&SlotType>,
    returns: &[OutputSlotContract],
) -> Result<(FunctionFit, BoundTypes)> {
    // TODO(Functions) bind a generic candidate's inputs to the members of the row they read.
    if candidate.is_generic() {
        return Err(unsupported_error!(
            "a scene taking any type, as a generic input does, called per row"
        )
        .fix("pick a scene whose inputs each take one type"));
    }
    // TODO(Functions) a scene computing its outputs by code alone (a Brick, a graph of Bricks)
    // has no op to call once per row: step 10 or 7b runs it per row.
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
    let mut fit = FunctionFit::Exact;
    for (index, (output, wanted)) in candidate.outputs.iter().zip(returns).enumerate() {
        fit = fit.max(fit_of_output(
            output,
            &placement,
            index,
            &wanted.slot_type(),
        )?);
    }
    Ok((fit, placement.bound_types))
}

/// How closely `output`, the `index`th of a scene placed at `placement`, fits `wanted`; errs
/// when it gives no subtype of it.
fn fit_of_output(
    output: &OutputSlot,
    placement: &Placement,
    index: usize,
    wanted: &SlotType,
) -> Result<FunctionFit> {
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
    Ok(if &given == wanted {
        FunctionFit::Exact
    } else {
        FunctionFit::Subtype
    })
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
