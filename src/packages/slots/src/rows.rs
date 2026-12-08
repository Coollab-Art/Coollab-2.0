//! A scene called on each row of a Table (a Filter's predicate): the input calling it takes a
//! function of the Table's columns ([`row_function_type`]), and each input of the scene reads the
//! column standing for it, one row at a time - the column playing its role, else the unroled
//! column of its type at the best rank ([`TypeRank`]), never one of its name: a name is the
//! user's, arbitrary, translated, renamed. Inputs of one type are paired in order with the
//! unroled columns of a rank, as a function's parameters are with a scene's inputs; more such
//! columns than inputs left to read them are ambiguous until the user gives the extra ones a role.

use crate::{
    BoundTypes, Carrier, Form, Genericity, InputSlot, InputSlotContract, Interface, LeafType,
    Member, OutputSlot, Parameter, Parameters, SlotId, SlotType, Table, TypeRank, ValueType,
};
use std::collections::BTreeMap;
use utils::{Error, OptionExt, Result, unsupported_error, user_error};

/// Where an input taking one value reads it, one row at a time, in the Table it is called on
/// ([`Interface::rows_read`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowSource {
    /// The leaf ([`SlotType::leaves`]) of the column the input reads.
    pub column_leaf: usize,
    /// The leaf of the column naming each row (`ElementRole::Id`), when the Table has one: its
    /// rows are told apart by it rather than by their index, so each keeps what it is through a
    /// sort.
    pub element_ids_leaf: Option<usize>,
}

/// An input reading one row at a time of what is passed into it.
#[derive(Clone, PartialEq, Debug)]
pub struct RowRead {
    /// What is passed into it: a Table.
    pub wired: SlotType,
    pub source: RowSource,
}

impl SlotType {
    /// Whether it is rows: a Table, or a column.
    pub fn is_rows(&self) -> bool {
        self.is_table() || self.column_type().is_some()
    }

    /// The column the output `output` of a scene called on each row gives, one of its values per
    /// row. Unsupported for an image, or any other output of more than one value: a column of
    /// them is undesigned.
    pub fn gathered_into_column(&self, output: &SlotId) -> Result<LeafType> {
        let refused = |what: &str| {
            unsupported_error!(
                "a column of a Table holding {what}, which the output '{output}' of a scene called on each row gives"
            )
            .fix("pick a scene giving single values")
        };
        match self {
            slot_type if slot_type.is_image() => Err(refused("images")),
            SlotType::Leaf(leaf) if *leaf.form() == Form::Value => {
                Ok(leaf.clone().in_form(Form::List))
            }
            SlotType::Leaf(_) | SlotType::Bundle { .. } => {
                Err(refused(&format!("values of a {self}")))
            }
        }
    }
}

/// The type of an input calling a scene on each row of `table` that gives values of `returns`:
/// a function of the Table's columns, one parameter per column, of the values it holds. `None`
/// for a Table of no column.
pub fn row_function_type(table: &Table, returns: &LeafType) -> Option<LeafType> {
    let parameters = (table.members().iter())
        .filter_map(|member| {
            let column = member.slot_type.column_type()?;
            Some(Parameter {
                id: member.id.to_string().into(),
                value_type: *column.value_type(),
            })
        })
        .collect();
    let parameters = Parameters::new(parameters).ok()?;
    Some(returns.clone().in_form(Form::Function { parameters }))
}

impl InputSlotContract {
    /// Taking a scene called on each row of the Table its generic input `table` is bound to: its
    /// bound type a function of that Table's columns giving the ValueType it declares
    /// ([`row_function_type`]).
    pub fn called_on_rows_of(self, table: SlotId) -> Self {
        Self {
            generic: Some(Genericity::CalledOnRowsOf(table)),
            ..self
        }
    }

    /// The input whose rows the scene fed to it is called on, for an input taking a scene called
    /// on each row ([`Self::called_on_rows_of`]).
    pub fn table_called_on(&self) -> Option<&SlotId> {
        match &self.generic {
            Some(Genericity::CalledOnRowsOf(table)) => Some(table),
            Some(Genericity::Subtype | Genericity::Parameter(_)) | None => None,
        }
    }

    /// The types `candidate` is bound to, called on each row of the Table its input
    /// [`Self::table_called_on`] is bound to in `bound_types`: unbound, since each of its inputs
    /// reads one value. A user error unless it is an input taking a scene called on each row, and
    /// `candidate` reads the rows ([`Interface::verify_reads_rows`]) and gives exactly one value
    /// of a subtype of what it returns.
    pub fn fit_called_on_rows(
        &self,
        candidate: &Interface,
        bound_types: &BoundTypes,
    ) -> Result<BoundTypes> {
        let (Some(table), Some(returns)) = (self.table_called_on(), self.leaf()) else {
            return Err(user_error!(
                "'{}' takes no scene called on each row",
                self.id
            ));
        };
        // TODO(Functions) bind a generic candidate's inputs to the columns they read.
        if candidate.is_generic() {
            return Err(unsupported_error!(
                "a scene taking any type, as a generic input does, called per row"
            )
            .fix("pick a scene whose inputs each take one type"));
        }
        // TODO(Compiler) a compute pass evaluating the scene's code over the rows, another
        // carrier of the same leaf (step 10): a Brick, a graph of Bricks, computes its outputs by
        // code alone, which no op calls once per row.
        let is_code = |output: &OutputSlot| output.contract.carrier() == Some(Carrier::Code);
        if candidate.outputs.iter().any(is_code) {
            return Err(unsupported_error!(
                "a scene computed by code alone, as a Brick is, cannot be called on each row yet"
            )
            .fix("pick a scene computing its outputs as data"));
        }
        let [output] = &candidate.outputs[..] else {
            return Err(user_error!(
                "it gives {} outputs, where one is wanted",
                candidate.outputs.len()
            ));
        };
        candidate.verify_reads_rows(bound_types.type_of(table))?;
        let placement = candidate.unbound_placement();
        let given = &placement.output_types[0];
        let wanted = SlotType::Leaf(returns.slot_type.clone().in_form(Form::Value));
        if !given.is_subtype_of(&wanted) {
            return Err(user_error!(
                "its output '{}' is a {given}, where a {wanted} is wanted",
                output.contract.id
            ));
        }
        Ok(placement.bound_types)
    }
}

impl Interface {
    /// Its inputs taking a scene called on each row ([`InputSlotContract::called_on_rows_of`]).
    pub fn inputs_called_on_rows(&self) -> impl Iterator<Item = &InputSlot> {
        (self.inputs.iter()).filter(|input| input.contract.table_called_on().is_some())
    }

    /// What each of its inputs `reading` reads of `rows`, a Table, called on each row: the column
    /// standing for it ([`columns_read`]). A user error where no column, or several, stand for
    /// one, or where the column holds values of another type than it takes - no conversion runs
    /// per row.
    pub fn rows_read(
        &self,
        rows: &SlotType,
        reading: &[&SlotId],
    ) -> Result<BTreeMap<SlotId, RowRead>> {
        let table = (rows.as_table())
            .with_internal_context(|| format!("calling a scene on the rows of a {rows}"))?;
        let inputs = (reading.iter())
            .map(|id| {
                (self.input(id.as_str()).map(|input| &input.contract))
                    .with_internal_context(|| format!("reading rows into '{id}', which it lacks"))
            })
            .collect::<Result<Vec<_>>>()?;
        let element_ids_leaf = (table.element_id_column())
            .map(|ids| table.leaf_of(ids))
            .transpose()?;
        let columns = columns_read(&table, &inputs)?;
        (inputs.iter().zip(columns))
            .map(|(input, column)| {
                let source = RowSource {
                    column_leaf: table.leaf_of(column)?,
                    element_ids_leaf,
                };
                let read = RowRead {
                    wired: rows.clone(),
                    source,
                };
                Ok((input.id.clone(), read))
            })
            .collect()
    }

    /// Errs, as the user's, on an input of a scene called on each row of `rows`, a Table, that
    /// reads no value of a row ([`Self::rows_read`]); while `rows` is unknown, on one taking more
    /// than one value. Inputs playing an inherited role are no row's: their caller fills them.
    pub fn verify_reads_rows(&self, rows: Option<&SlotType>) -> Result<()> {
        let reading: Vec<&SlotId> = (self.positional_inputs())
            .map(|input| &input.contract.id)
            .collect();
        match rows {
            Some(rows) => self.rows_read(rows, &reading).map(|_| ()),
            None => {
                for input in self.positional_inputs() {
                    if input.contract.slot_type().single_value_type().is_none() {
                        return Err(user_error!(
                            "its input '{}' takes a {}, which is not one value of a row",
                            input.contract.id,
                            input.contract.slot_type()
                        ));
                    }
                }
                Ok(())
            }
        }
    }

    /// Errors on the first input called on the rows of what is no generic Table input.
    pub(crate) fn verify_inputs_called_on_rows(&self) -> Result<()> {
        for input in self.inputs_called_on_rows() {
            let Some(table) = input.contract.table_called_on() else {
                continue;
            };
            let is_any_table = (self.input(table.as_str())).is_some_and(|table| {
                table.contract.generic == Some(Genericity::Subtype)
                    && table.contract.slot_type().is_table()
            });
            if !is_any_table {
                return Err(user_error!(
                    "'{}' is called on the rows of '{table}', which takes no Table of any columns",
                    input.contract.id
                ));
            }
        }
        Ok(())
    }
}

/// The column of `table` each of `inputs` reads, in their order: for an input playing a role,
/// the column playing it; else, and for one whose role no column plays, an unroled column at the
/// best [`TypeRank`] for its ValueType, paired in order. Each column read by one input at most.
/// A user error where a rank has more columns than inputs to read them. Then, since no
/// conversion runs per row, a user error where the column holds values of another ValueType than
/// its input takes.
fn columns_read<'a>(table: &'a Table, inputs: &[&InputSlotContract]) -> Result<Vec<&'a Member>> {
    let columns: Vec<&Member> = (table.members().iter())
        .filter(|member| member.slot_type.column_type().is_some())
        .collect();
    let value_type_of = |input: &InputSlotContract| {
        let slot_type = input.slot_type();
        (slot_type.single_value_type().copied()).ok_or_else(|| {
            user_error!(
                "its input '{}' takes a {slot_type}, which is not one value of a row",
                input.id
            )
        })
    };
    let wanted = inputs
        .iter()
        .map(|input| value_type_of(input))
        .collect::<Result<Vec<_>>>()?;
    let mut matched: Vec<Option<usize>> = vec![None; inputs.len()];
    // By role.
    for (index, input) in inputs.iter().enumerate() {
        let Some(role) = &input.role else {
            continue;
        };
        matched[index] = (0..columns.len())
            .find(|&at| !matched.contains(&Some(at)) && columns[at].role.as_ref() == Some(role));
    }
    // Then among the unroled columns, by rank, best first: the inputs of one ValueType paired in
    // order with the columns at that rank, as a function's parameters are with a scene's inputs
    // (`Signature::arguments_in`); more columns than inputs left to read them are ambiguous.
    let mut by_value_type: Vec<(ValueType, Vec<usize>)> = Vec::new();
    for (index, value_type) in wanted.iter().enumerate() {
        match by_value_type.iter_mut().find(|(of, _)| of == value_type) {
            Some((_, indices)) => indices.push(index),
            None => by_value_type.push((*value_type, vec![index])),
        }
    }
    let rank = |value_type: ValueType, at: usize| {
        let column = columns[at].slot_type.column_type()?;
        TypeRank::between(value_type, *column.value_type())
    };
    for type_rank in TypeRank::BEST_FIRST {
        for (value_type, indices) in &by_value_type {
            let unmatched: Vec<usize> = (indices.iter().copied())
                .filter(|&index| matched[index].is_none())
                .collect();
            if unmatched.is_empty() {
                continue;
            }
            let found: Vec<usize> = (0..columns.len())
                .filter(|&at| {
                    !matched.contains(&Some(at))
                        && columns[at].role.is_none()
                        && rank(*value_type, at) == Some(type_rank)
                })
                .collect();
            if found.len() > unmatched.len() {
                let quoted = |ids: Vec<&SlotId>| {
                    let quoted: Vec<String> = ids.iter().map(|id| format!("'{id}'")).collect();
                    quoted.join(", ")
                };
                return Err(user_error!(
                    "the Table has more columns than {} could read: {}",
                    quoted(unmatched.iter().map(|&index| &inputs[index].id).collect()),
                    quoted(found.iter().map(|&at| &columns[at].id).collect())
                )
                .fix("give a role to each column none of them should read, in the Table's tab"));
            }
            // TODO(Tables) Equal counts pair by column order, so swapping two columns of a type in
            // the Table flips which input reads which (a Filter's predicate compares the other way
            // round): let the user see and pick the pairing in a later Table step.
            for (index, at) in unmatched.into_iter().zip(found) {
                matched[index] = Some(at);
            }
        }
    }
    (inputs.iter().zip(&wanted).zip(matched))
        .map(|((input, wanted), at)| {
            let Some(at) = at else {
                return Err(no_column_for(input, *wanted));
            };
            let column = columns[at];
            let holds = column
                .slot_type
                .column_type()
                .map(|column| *column.value_type());
            if holds != Some(*wanted) {
                return Err(user_error!(
                    "its input '{}' takes a {}, but the column '{}' it reads holds {}",
                    input.id,
                    wanted.label(),
                    column.id,
                    column.slot_type
                )
                .fix("pick a scene taking the values of the column"));
            }
            Ok(column)
        })
        .collect()
}

/// No column of the Table a scene is called on stands for its input `input`, taking a value of
/// `wanted`.
fn no_column_for(input: &InputSlotContract, wanted: ValueType) -> Error {
    let id = &input.id;
    let wanted = wanted.label();
    match &input.role {
        Some(role) => user_error!(
            "the Table has no column playing {role}, nor one of {wanted}, to read into '{id}'"
        )
        .fix(format!(
            "give one of its columns the role {role}, in the Table's tab"
        )),
        None => {
            user_error!("the Table has no column of {wanted}, with no role, to read into '{id}'")
                .fix(format!("add a column of {wanted} to the Table"))
        }
    }
}

#[cfg(test)]
mod tests;
