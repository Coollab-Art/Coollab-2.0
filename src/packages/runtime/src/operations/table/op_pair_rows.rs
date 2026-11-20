use super::row_pairing::{RowTable, paired_rows, row_index};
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
    pub tables: Vec<RowTable>,
}

impl Execute for OpPairRows {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let tables = self
            .tables
            .iter()
            .map(|table| table.rows(|pin| ctx.resolve(pin)))
            .collect::<Result<Vec<_>>>()?;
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
                        row_index(*row)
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
