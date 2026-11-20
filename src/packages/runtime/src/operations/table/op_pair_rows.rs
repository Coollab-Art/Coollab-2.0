use super::row_pairing::{TableRows, paired_rows};
use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;

/// Which rows of several Tables go together, as a UiNode applied to every
/// row pairs them (`paired_rows`): by their element ids when each Table has
/// them, else by their index. One output per Table, the index of its row
/// in each pair, in order (a column of integers, which `OpGatherElements`
/// gathers each of its columns by): what Add columns joins two Tables with.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpPairRows {
    pub label: Option<String>,
    #[input_pins]
    pub tables: Vec<PairedTable>,
}

/// A Table whose rows are paired.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct PairedTable {
    /// The input it is wired into, which an error names it by.
    pub wired_into: String,
    /// One of its columns, which counts its rows.
    pub counted: UntypedInputPin,
    /// The column naming each of its rows, when it has one.
    pub element_ids: Option<UntypedInputPin>,
}

impl Execute for OpPairRows {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let mut tables = Vec::with_capacity(self.tables.len());
        for table in &self.tables {
            let count = column(ctx, table.counted.from)?.len();
            let element_ids = table
                .element_ids
                .as_ref()
                .map(|element_ids| column(ctx, element_ids.from))
                .transpose()?;
            tables.push(TableRows::read(
                count,
                element_ids.as_ref(),
                &table.wired_into,
            )?);
        }
        let wired_into: Vec<&str> = self
            .tables
            .iter()
            .map(|table| table.wired_into.as_str())
            .collect();
        let paired = paired_rows(&tables, &wired_into)?;
        let outputs = (0..self.tables.len())
            .map(|table| {
                let rows = paired
                    .iter()
                    .map(|rows| {
                        let row = rows
                            .get(table)
                            .with_internal_context(|| format!("no table {table} is paired"))?;
                        i64::try_from(*row).internal_context("a row index past an i64")
                    })
                    .collect::<Result<Vec<i64>>>()?;
                Ok(Data::Buffer(BufferData::from_cpu(
                    ctx.output_key(table),
                    rows,
                )))
            })
            .collect::<Result<_>>()?;
        Ok(ExecuteOutcome::Ready(outputs))
    }
}

/// The column `from` holds.
fn column(ctx: &mut GpuContext, from: Operand) -> Result<BufferData> {
    match ctx.resolve_data(from)? {
        Data::Buffer(column) => Ok(column),
        other => Err(internal_error!(
            "rows are paired by a {}, not a column",
            <&str>::from(&other)
        )),
    }
}

impl OpTraits for OpPairRows {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        config_key: |op, _| Ok(Key::of(op)),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
