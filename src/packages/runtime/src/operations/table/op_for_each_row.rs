use super::row_pairing::{RowIdentities, paired_rows, resolved_column};
use crate::operations::AuthoredId;
use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;
use slots::prelude::Value;

/// Calls `body` once per row of the tables its arguments read rows of - a
/// UiNode applied to every row of a Table wired into an input taking one
/// value (an implicit map) - and gathers each of its outputs into a column:
/// the columns of a Table with a row per call. Each call is one repetition
/// of a single body (`Callees::Repeated`), its state and its cache kept
/// under the row's identity (`CallIndex::Repeated`): its element id when
/// its table has one, else its index. So a row keeps its state through a
/// sort, and a row whose values did not change is not called again. Several
/// tables are paired row by row: by their element ids when each has them,
/// else by their index, which then must count as many rows in each. See
/// `263-Table Operations.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpForEachRow {
    pub label: Option<String>,
    pub body: FunctionId,
    /// What each parameter of `body` gets, in its order.
    #[input_pins]
    pub arguments: Vec<RowArgument>,
    /// The tables the arguments read rows of.
    #[input_pins]
    pub tables: Vec<RowTable>,
    /// How each output of `body` is gathered, in its order: a column of
    /// this encoding, a Table's (`SimpleType::column_encoding`).
    pub columns: Vec<Encoding>,
    /// The UiNode applied to every row, if one is: what each row's state is
    /// kept under, across a recompile, as a call's.
    pub placed_by: Option<AuthoredId>,
}

/// What one parameter of a body called per row gets.
#[derive(Debug, Clone, Hash, InputPins)]
pub enum RowArgument {
    /// The same value for every row.
    Shared(UntypedInputPin),
    /// The element of the row in `column`, of the table at `table`.
    Row {
        table: usize,
        column: UntypedInputPin,
    },
}

/// A table whose rows a body is called on.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct RowTable {
    /// The input it is wired into, which an error names it by.
    pub wired_into: String,
    /// The column naming each of its rows, when it has one.
    pub element_ids: Option<UntypedInputPin>,
}

impl OpForEachRow {
    /// Not the UiNode placing it, as a call's (`OpCall::config_key`).
    fn config_key(&self) -> Key {
        let OpForEachRow {
            label,
            body,
            arguments,
            tables,
            columns,
            placed_by: _,
        } = self;
        Key::of(&(label, body, arguments, tables, columns))
    }

    /// The arguments every row's call reads from a pin, each with its
    /// position among `arguments`. Their order is `argument_pins`', which a
    /// planned call's `PlannedArgument::Pin` indexes.
    fn shared_arguments(&self) -> impl Iterator<Item = (usize, &UntypedInputPin)> {
        self.arguments
            .iter()
            .enumerate()
            .filter_map(|(position, argument)| match argument {
                RowArgument::Shared(pin) => Some((position, pin)),
                RowArgument::Row { .. } => None,
            })
    }

    fn shared_pins(&self) -> Vec<Operand> {
        self.shared_arguments().map(|(_, pin)| pin.from).collect()
    }

    /// A call per row, the tables paired, each passed its row's elements.
    fn plan(&self, ctx: &PlanContext<'_>) -> Result<CallPlan> {
        let tables = (0..self.tables.len())
            .map(|table| self.rows_of(table, ctx))
            .collect::<Result<Vec<_>>>()?;
        let wired_into: Vec<&str> = self
            .tables
            .iter()
            .map(|table| table.wired_into.as_str())
            .collect();
        let paired = paired_rows(&tables, &wired_into)?;
        let mut sources = Vec::with_capacity(self.arguments.len());
        for argument in &self.arguments {
            sources.push(match argument {
                RowArgument::Shared(_) => None,
                RowArgument::Row { table, column } => {
                    Some((*table, resolved_column(ctx.resolve_data(column.from)?)?))
                }
            });
        }
        let mut shared_index = vec![None; self.arguments.len()];
        for (index, (position, _)) in self.shared_arguments().enumerate() {
            if let Some(slot) = shared_index.get_mut(position) {
                *slot = Some(index);
            }
        }
        let mut identities = Vec::with_capacity(paired.len());
        let mut calls = Vec::with_capacity(paired.len());
        for rows in paired {
            let identity = Key::of(
                &tables
                    .iter()
                    .zip(&rows)
                    .map(|(table, &row)| table.identity(row))
                    .collect::<Result<Vec<_>>>()?,
            );
            let arguments = row_arguments(&rows, &sources, &shared_index)?;
            identities.push(identity);
            calls.push(PlannedCall::whole(CallIndex::Repeated(identity), arguments));
        }
        Ok(CallPlan::calls(Key::of(&identities), calls, None))
    }

    /// The rows of the table at `table`: as many as its first column read,
    /// each told apart by its element id when it has them
    /// (`RowIdentities::identified`).
    fn rows_of(&self, table: usize, ctx: &PlanContext<'_>) -> Result<RowIdentities> {
        let read = self
            .tables
            .get(table)
            .with_internal_context(|| format!("no table {table} is read"))?;
        let column = self
            .arguments
            .iter()
            .find_map(|argument| match argument {
                RowArgument::Row { table: of, column } if *of == table => Some(column),
                RowArgument::Shared(_) | RowArgument::Row { .. } => None,
            })
            .with_internal_context(|| format!("no argument reads a row of table {table}"))?;
        let count = resolved_column(ctx.resolve_data(column.from)?)?.len();
        let element_ids = read
            .element_ids
            .as_ref()
            .map(|element_ids| resolved_column(ctx.resolve_data(element_ids.from)?))
            .transpose()?;
        RowIdentities::identified(count, element_ids.as_ref(), &read.wired_into)
    }
}

/// What each argument of the call on the paired `rows` gets: a shared one,
/// its pin at `shared_index`; one reading rows, from its column in
/// `sources`, the element of its table's row.
fn row_arguments(
    rows: &[usize],
    sources: &[Option<(usize, BufferData)>],
    shared_index: &[Option<usize>],
) -> Result<Vec<PlannedArgument>> {
    sources
        .iter()
        .zip(shared_index)
        .map(|(source, shared)| match (source, shared) {
            (None, Some(index)) => Ok(PlannedArgument::Pin(*index)),
            (Some((table, column)), None) => {
                let row = *rows
                    .get(*table)
                    .with_internal_context(|| format!("no table {table} is paired"))?;
                Ok(PlannedArgument::Data(KeyedData::of_value(
                    column.element_value(row)?,
                )))
            }
            (None, None) | (Some(_), Some(_)) => Err(internal_error!(
                "an argument both shared and reading rows, or neither"
            )),
        })
        .collect()
}

impl Execute for OpForEachRow {
    /// Each row's call, its outputs gathered into the columns.
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let count = ctx.planned_call_count();
        let mut gathered: Vec<Vec<Value>> = vec![Vec::with_capacity(count); self.columns.len()];
        for index in 0..count {
            let CallOutcome::Outputs(outputs) = ctx.make_planned_call(index)? else {
                return Ok(ExecuteOutcome::Pending);
            };
            for (column, output) in gathered.iter_mut().zip(outputs) {
                match output.map(|output| output.data) {
                    Some(Data::Value(value)) => column.push(value),
                    Some(other) => {
                        return Err(internal_error!(
                            "a row's call gives a {}, not a value",
                            <&str>::from(&other)
                        ));
                    }
                    None => return Err(internal_error!("a row's call computed not every output")),
                }
            }
        }
        let columns = self
            .columns
            .iter()
            .zip(&gathered)
            .enumerate()
            .map(|(index, (encoding, values))| {
                BufferData::from_values(ctx.output_key(index), *encoding, values).map(Data::Buffer)
            })
            .collect::<Result<_>>()?;
        Ok(ExecuteOutcome::Ready(columns))
    }
}

impl OpTraits for OpForEachRow {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: false,
        reads_files: false,
        placeholder_while_pending: |_| None,
        config_key: |op, _| Ok(op.config_key()),
        keying: Keying::Plan(Planner {
            callees: |op, _| Ok(Callees::Repeated(op.body)),
            argument_pins: |op| op.shared_pins(),
            // A scene's roles are its arguments, as a call's.
            forwarded_roles: |_| None,
            reads_state: false,
            plan_changes_state: |_| false,
            plan: |op, ctx| op.plan(ctx),
        }),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
