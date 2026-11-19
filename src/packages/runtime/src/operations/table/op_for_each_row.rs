use crate::operations::AuthoredId;
use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;
use slots::prelude::Value;
use std::collections::HashMap;

/// Calls `body` once per row of the tables its arguments read rows of - a
/// UiNode applied to every row of a Table wired into an input taking one
/// value (an implicit map) - and gathers each of its outputs into a column:
/// the columns of a Table with a row per call. Each call is one repetition
/// of a single body (`Callees::Repeated`), its state and its cache kept
/// under the row's identity (`CallIndex::Repeated`): its element id when
/// its table has one, else its index. So a row keeps its state through a
/// sort, and a row whose values did not change is not called again. Several
/// tables are paired row by row: by their element ids when each has them,
/// else by their index, which then must count as many rows in each.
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
    /// this encoding, a Table's (`csv_cell_encoding`).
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

/// The rows of one table: how many, and what tells each apart.
struct TableRows {
    count: usize,
    /// One per row, `None` when the table has no element ids.
    ids: Option<Vec<Key>>,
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

    /// The arguments every row's call reads from a pin, in order.
    fn shared_pins(&self) -> Vec<Operand> {
        self.arguments
            .iter()
            .filter_map(|argument| match argument {
                RowArgument::Shared(pin) => Some(pin.from),
                RowArgument::Row { .. } => None,
            })
            .collect()
    }

    /// A call per row, the tables paired, each passed its row's elements.
    fn plan(&self, ctx: &PlanContext<'_>) -> Result<CallPlan> {
        let tables = (0..self.tables.len())
            .map(|table| self.rows_of(table, ctx))
            .collect::<Result<Vec<_>>>()?;
        let paired = self.paired(&tables)?;
        let columns: Vec<Option<BufferData>> = self
            .arguments
            .iter()
            .map(|argument| match argument {
                RowArgument::Shared(_) => Ok(None),
                RowArgument::Row { column, .. } => buffer(ctx, column.from).map(Some),
            })
            .collect::<Result<_>>()?;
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
            // Its index among the shared arguments: what `shared_pins` lists.
            let mut shared = 0;
            let mut arguments = Vec::with_capacity(self.arguments.len());
            for (argument, column) in self.arguments.iter().zip(&columns) {
                arguments.push(match (argument, column) {
                    (RowArgument::Shared(_), _) => {
                        let pin = PlannedArgument::Pin(shared);
                        shared += 1;
                        pin
                    }
                    (RowArgument::Row { table, .. }, Some(column)) => {
                        let row = *rows
                            .get(*table)
                            .with_internal_context(|| format!("no table {table} is paired"))?;
                        PlannedArgument::Data(KeyedData::of_value(column.element_value(row)?))
                    }
                    (RowArgument::Row { .. }, None) => {
                        return Err(internal_error!("a row's column was not read"));
                    }
                });
            }
            identities.push(identity);
            calls.push(PlannedCall::whole(CallIndex::Repeated(identity), arguments));
        }
        Ok(CallPlan::calls(Key::of(&identities), calls, None))
    }

    /// The rows of the table at `table`: as many as its first column read,
    /// each told apart by its element id when it has them. Errs when two
    /// rows share one.
    fn rows_of(&self, table: usize, ctx: &PlanContext<'_>) -> Result<TableRows> {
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
        let count = buffer(ctx, column.from)?.len();
        let Some(element_ids) = &read.element_ids else {
            return Ok(TableRows { count, ids: None });
        };
        let element_ids = buffer(ctx, element_ids.from)?;
        let mut ids = Vec::with_capacity(element_ids.len());
        let mut seen = HashMap::with_capacity(element_ids.len());
        for row in 0..element_ids.len() {
            let id = Key::of(&element_ids.element_value(row)?);
            if let Some(first) = seen.insert(id, row) {
                return Err(user_error!(
                    "rows {first} and {row} of the table wired into '{}' have the same element id",
                    read.wired_into
                )
                .fix("give each row an element id of its own"));
            }
            ids.push(id);
        }
        Ok(TableRows {
            count,
            ids: Some(ids),
        })
    }

    /// The rows called, each as its row in every table: the first table's,
    /// in order, each paired with the row of the same element id in the
    /// others - one missing from any of them is left out - or, when a table
    /// has no element ids, with the row at its index, every table then
    /// counting as many rows.
    fn paired(&self, tables: &[TableRows]) -> Result<Vec<Vec<usize>>> {
        let Some(first) = tables.first() else {
            return Err(internal_error!("a body is called per row of no table"));
        };
        let all_ids: Option<Vec<&Vec<Key>>> =
            tables.iter().map(|table| table.ids.as_ref()).collect();
        match all_ids {
            Some(ids) if tables.len() > 1 => {
                let rows_by_id: Vec<HashMap<Key, usize>> = ids
                    .iter()
                    .map(|ids| ids.iter().enumerate().map(|(row, id)| (*id, row)).collect())
                    .collect();
                Ok(ids
                    .first()
                    .into_iter()
                    .flat_map(|first_ids| first_ids.iter())
                    .filter_map(|id| {
                        rows_by_id
                            .iter()
                            .map(|rows| rows.get(id).copied())
                            .collect()
                    })
                    .collect())
            }
            Some(_) | None => {
                if let Some((index, other)) = tables
                    .iter()
                    .enumerate()
                    .find(|(_, table)| table.count != first.count)
                {
                    let names = |table: usize| {
                        self.tables
                            .get(table)
                            .map_or("?", |table| table.wired_into.as_str())
                    };
                    return Err(user_error!(
                        "the tables wired into '{}' and '{}' have {} and {} rows, which cannot be paired",
                        names(0),
                        names(index),
                        first.count,
                        other.count
                    )
                    .fix("wire tables of as many rows, or give each an element_id column to pair their rows by"));
                }
                Ok((0..first.count)
                    .map(|row| vec![row; tables.len()])
                    .collect())
            }
        }
    }
}

impl TableRows {
    /// What tells `row` apart from the table's other rows.
    fn identity(&self, row: usize) -> Result<Key> {
        match &self.ids {
            Some(ids) => ids.get(row).copied().with_internal_context(|| {
                format!("row {row} of a table of {} element ids", ids.len())
            }),
            None => Ok(Key::of(&row)),
        }
    }
}

/// The column `from` holds, which a plan reads.
fn buffer(ctx: &PlanContext<'_>, from: Operand) -> Result<BufferData> {
    match ctx.resolve_data(from)? {
        Data::Buffer(buffer) => Ok(buffer),
        other => Err(internal_error!(
            "a row is read out of a {}, not a column",
            <&str>::from(&other)
        )),
    }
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
