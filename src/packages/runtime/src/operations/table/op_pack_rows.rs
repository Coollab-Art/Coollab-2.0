use crate::operations::gpu::write_ubo_bytes;
use crate::prelude::*;
use slots::Narrowing;
use slots::prelude::{NumberValue, Value};

/// The rows of a Table's columns packed into one buffer of 32-bit floats, as a shader reads a
/// Table through a single storage binding: the row count first, then each row's members one after
/// the other, each in its encoding of `encodings` (a colour linear and premultiplied, an option
/// its index), `columns[i]` in `encodings[i]`. Recomputed only when a column changes - for an
/// authored table, when its version does.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpPackRows {
    pub columns: Vec<InputPin<DtyAnyBuffer>>,
    pub encodings: Vec<Encoding>,
}

impl Execute for OpPackRows {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        if self.columns.len() != self.encodings.len() {
            return Err(internal_error!(
                "{} columns packed in {} encodings",
                self.columns.len(),
                self.encodings.len()
            ));
        }
        let columns = (self.columns.iter())
            .map(|column| ctx.resolve(column))
            .collect::<Result<Vec<_>>>()?;
        let row_count = columns.first().map_or(0, BufferData::capacity);
        if let Some(column) = columns.iter().find(|column| column.capacity() != row_count) {
            return Err(internal_error!(
                "a Table's columns of {row_count} and {} rows",
                column.capacity()
            ));
        }
        let packed = pack_rows(&columns, &self.encodings, row_count)?;
        Ok(ExecuteOutcome::Ready(vec![Data::Buffer(BufferData::from_cpu(
            ctx.output_key(0),
            packed,
        ))]))
    }
}

/// [`OpPackRows`]'s floats: the row count, then each row.
fn pack_rows(columns: &[BufferData], encodings: &[Encoding], row_count: usize) -> Result<Vec<f32>> {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a row count past 2^24 is not a Table a shader reads"
    )]
    let mut bytes = Vec::from(bytemuck::bytes_of(&(row_count as f32)));
    for row in 0..row_count {
        for (column, encoding) in columns.iter().zip(encodings) {
            let value = match column.element_value(row)? {
                // An option, stored as its index, read as a number.
                #[expect(
                    clippy::cast_precision_loss,
                    reason = "an option's index is small"
                )]
                Value::Integer(index) if matches!(encoding, Encoding::Number(_)) => {
                    Value::Number(NumberValue(index.0 as f64))
                }
                value => value,
            };
            write_ubo_bytes((&value).into(), encoding, Narrowing::Clamp, &mut bytes)?;
        }
    }
    Ok(bytemuck::pod_collect_to_vec(&bytes))
}

impl OpTraits for OpPackRows {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The count first, then each row's members, a colour linear and premultiplied.
    #[test]
    fn each_row_follows_the_count() {
        let positions = BufferData::from_cpu(Key::of(&0), vec![0.0_f64, 1.0]);
        let options = BufferData::from_cpu(Key::of(&1), vec![2_i64, 0]);
        let packed = pack_rows(
            &[positions, options],
            &[
                Encoding::Number(FloatWidth::F32),
                Encoding::Number(FloatWidth::F32),
            ],
            2,
        )
        .unwrap();
        assert_eq!(packed, [2.0, 0.0, 2.0, 1.0, 0.0]);
        assert_eq!(pack_rows(&[], &[], 0).unwrap(), [0.0]);
    }
}
