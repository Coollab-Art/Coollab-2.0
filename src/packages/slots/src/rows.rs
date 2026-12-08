//! A scene called on each row of a Table (a Filter's predicate): the input calling it takes a
//! function of the Table's columns ([`row_function_type`]), and each input of the scene reads the
//! column standing for it, one row at a time, matched as a function's parameters are with a
//! scene's inputs (`match_by_role_then_rank`): the column playing its role, else a column of its
//! ValueType, never one of its name - a name is the user's, arbitrary, translated, renamed. Inputs
//! of one type are paired in order with the columns of that type; more such columns than inputs
//! left to read them are ambiguous until the user gives the extra ones a role.

use crate::matching::{Ties, TypeRank, match_by_role_then_rank};
use crate::{
    BoundTypes, Carrier, ElementRole, Form, Genericity, InputSlot, InputSlotContract, Interface,
    LeafType, Member, OutputSlot, Parameter, Parameters, SlotId, SlotType, Table, ValueType,
};
use std::collections::BTreeMap;
use strum::IntoEnumIterator;
use utils::{Error, OptionExt, Result, internal_error, unsupported_error, user_error};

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
/// for a Table of no column; an error where a column's id names no parameter.
pub fn row_function_type(table: &Table, returns: &LeafType) -> Result<Option<LeafType>> {
    let parameters: Vec<Parameter> = (table.members().iter())
        .filter_map(|member| {
            let column = member.slot_type.column_type()?;
            Some(Parameter {
                id: member.id.to_string().into(),
                value_type: *column.value_type(),
            })
        })
        .collect();
    if parameters.is_empty() {
        return Ok(None);
    }
    let parameters = Parameters::new(parameters)?;
    Ok(Some(returns.clone().in_form(Form::Function { parameters })))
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
    pub fn table_input_called_on(&self) -> Option<&SlotId> {
        match &self.generic {
            Some(Genericity::CalledOnRowsOf(table)) => Some(table),
            Some(Genericity::Subtype | Genericity::Parameter(_)) | None => None,
        }
    }

    /// Whether it takes a scene called on each row ([`Self::called_on_rows_of`]).
    pub fn is_called_on_rows(&self) -> bool {
        self.table_input_called_on().is_some()
    }

    /// The types `candidate`, fed to it, is bound to, called on each row of the Table its input
    /// [`Self::table_input_called_on`] is bound to in `bound_types`: the candidate's own declared
    /// types, since each of its inputs reads one value. A user error unless `candidate` reads the
    /// rows ([`Interface::verify_reads_rows`]) and gives exactly one value of a subtype of what it
    /// returns; an internal one for an input taking no scene called on each row.
    pub fn bound_types_called_on_rows(
        &self,
        candidate: &Interface,
        bound_types: &BoundTypes,
    ) -> Result<BoundTypes> {
        let (Some(table), Some(returns)) = (self.table_input_called_on(), self.leaf()) else {
            return Err(internal_error!(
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
        let rows = match bound_types.type_of(table) {
            Some(rows) => Some((rows.as_table()).with_internal_context(|| {
                format!("'{table}' is bound to a {rows}, where a Table is called on")
            })?),
            None => None,
        };
        candidate.verify_reads_rows(rows.as_ref())?;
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
        (self.inputs.iter()).filter(|input| input.contract.is_called_on_rows())
    }

    /// What each of its inputs `reading` reads of `table`, called on each row: the column standing
    /// for it ([`columns_read`]). A user error where no column, or several, stand for one, or
    /// where the column playing its role holds values of another type than it takes - no
    /// conversion runs per row.
    pub fn rows_read(
        &self,
        table: &Table,
        reading: &[&SlotId],
    ) -> Result<BTreeMap<SlotId, RowSource>> {
        let inputs = (reading.iter())
            .map(|id| {
                (self.input(id.as_str()).map(|input| &input.contract))
                    .with_internal_context(|| format!("reading rows into '{id}', which it lacks"))
            })
            .collect::<Result<Vec<_>>>()?;
        let element_ids_leaf = (table.element_id_column())
            .map(|ids| table.leaf_of(ids))
            .transpose()?;
        let columns = columns_read(table, &inputs)?;
        (inputs.iter().zip(columns))
            .map(|(input, column)| {
                let source = RowSource {
                    column_leaf: table.leaf_of(column)?,
                    element_ids_leaf,
                };
                Ok((input.id.clone(), source))
            })
            .collect()
    }

    /// [`Self::rows_read`] by each of its positional inputs: every input but those playing an
    /// inherited role, which their caller fills.
    pub fn rows_read_by_positional_inputs(
        &self,
        table: &Table,
    ) -> Result<BTreeMap<SlotId, RowSource>> {
        let reading: Vec<&SlotId> = (self.positional_inputs())
            .map(|input| &input.contract.id)
            .collect();
        self.rows_read(table, &reading)
    }

    /// Errs, as the user's, on an input of a scene called on each row of `table` that reads no
    /// value of a row ([`Self::rows_read_by_positional_inputs`]); while `table` is unknown, on one
    /// taking more than one value.
    pub fn verify_reads_rows(&self, table: Option<&Table>) -> Result<()> {
        if let Some(table) = table {
            return self.rows_read_by_positional_inputs(table).map(|_| ());
        }
        for input in self.positional_inputs() {
            single_value_read(&input.contract)?;
        }
        Ok(())
    }

    /// Errors on the first input called on the rows of what is no generic Table input.
    pub(crate) fn verify_inputs_called_on_rows(&self) -> Result<()> {
        let called_on = (self.inputs.iter()).filter_map(|input| {
            (input.contract.table_input_called_on()).map(|table| (&input.contract.id, table))
        });
        for (input, table) in called_on {
            let is_any_table = (self.input(table.as_str())).is_some_and(|table| {
                table.contract.generic == Some(Genericity::Subtype)
                    && table.contract.slot_type().is_table()
            });
            if !is_any_table {
                return Err(user_error!(
                    "'{input}' is called on the rows of '{table}', which takes no Table of any columns"
                ));
            }
        }
        Ok(())
    }
}

/// The column of `table` each of `inputs` reads, in their order, matched as a function's
/// parameters are with a scene's inputs ([`match_by_role_then_rank`]): the column playing its
/// role, else one of its ValueType, those playing no role first; inputs of one type paired in
/// order with the columns of that type, more of them than inputs a user error
/// ([`tied_columns`]).
fn columns_read<'a>(table: &'a Table, inputs: &[&InputSlotContract]) -> Result<Vec<&'a Member>> {
    let (columns, holding): (Vec<&Member>, Vec<ValueType>) = (table.members().iter())
        .filter_map(|member| Some((member, *member.slot_type.column_type()?.value_type())))
        .unzip();
    let wanted = (inputs.iter())
        .map(|input| single_value_read(input))
        .collect::<Result<Vec<_>>>()?;
    // TODO(Tables) Equal counts pair by column order, so swapping two columns of a type in the
    // Table flips which input reads which (a Filter's predicate compares the other way round):
    // let the user see and pick the pairing in a later Table step.
    let tied = |tied_inputs: &[usize], tied_columns_at: &[usize]| {
        tied_columns(
            &(tied_inputs.iter().map(|&at| &inputs[at].id)).collect::<Vec<_>>(),
            &(tied_columns_at.iter().map(|&at| columns[at])).collect::<Vec<_>>(),
            holding[tied_columns_at[0]],
        )
    };
    let matched = match_by_role_then_rank(
        &(inputs.iter().map(|input| input.role.as_ref())).collect::<Vec<_>>(),
        &(columns.iter().map(|column| column.role.as_ref())).collect::<Vec<_>>(),
        |input, column| TypeRank::between(wanted[input], holding[column]),
        // TODO(Tables) every rank of `TypeRank::BEST_FIRST` once a row's value is converted into
        // what the input reading it takes: no conversion runs per row, so a column is read only
        // by an input of its ValueType.
        &[TypeRank::Same],
        Ties::Refused(&tied),
        |input, column| mistyped_column(inputs[input], wanted[input], columns[column]),
    )?;
    (inputs.iter().zip(&wanted).zip(matched))
        .map(|((input, wanted), at)| {
            let at = at.ok_or_else(|| no_column_for(input, *wanted))?;
            // Matched at `TypeRank::Same` alone.
            if holding[at] != *wanted {
                return Err(internal_error!(
                    "'{}' reads the column '{}', which holds no {}",
                    input.id,
                    columns[at].id,
                    wanted.label()
                ));
            }
            Ok(columns[at])
        })
        .collect()
}

/// The ValueType of the one value `input` reads of a row; a user error for an input taking more
/// than one.
fn single_value_read(input: &InputSlotContract) -> Result<ValueType> {
    let slot_type = input.slot_type();
    (slot_type.single_value_type().copied()).ok_or_else(|| {
        user_error!(
            "its input '{}' takes a {slot_type}, which is not one value of a row",
            input.id
        )
    })
}

/// The columns `columns`, of `holding`, are more than the inputs `inputs` that could read them.
/// The fix gives the extra columns a role where one can be played by `holding`; else, only
/// removing them or reading each can tell them apart.
fn tied_columns(inputs: &[&SlotId], columns: &[&Member], holding: ValueType) -> Error {
    let quoted = |ids: Vec<&SlotId>| {
        let quoted: Vec<String> = ids.iter().map(|id| format!("'{id}'")).collect();
        quoted.join(", ")
    };
    let error = user_error!(
        "the Table has more columns than {} could read: {}",
        quoted(inputs.to_vec()),
        quoted(columns.iter().map(|column| &column.id).collect())
    );
    if ElementRole::iter().any(|role| role.can_be_played_by(holding)) {
        error.fix("give a role to each column none of them should read, in the Table's tab")
    } else {
        error
            .fix("remove from the Table the columns none of them should read")
            .fix("pick a scene with an input for each column")
    }
}

/// `column` plays the role of `input`, taking a value of `wanted`, but holds another ValueType.
fn mistyped_column(input: &InputSlotContract, wanted: ValueType, column: &Member) -> Error {
    user_error!(
        "its input '{}' takes a {}, but the column '{}' playing its role holds {}",
        input.id,
        wanted.label(),
        column.id,
        column.slot_type
    )
    .fix("pick a scene taking the values of the column")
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
        None => user_error!("the Table has no column of {wanted} to read into '{id}'")
            .fix(format!("add a column of {wanted} to the Table")),
    }
}

#[cfg(test)]
mod tests;
