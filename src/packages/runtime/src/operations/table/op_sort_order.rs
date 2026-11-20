use crate::jobs::{Job, JobLane};
use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;
use slots::prelude::{BoolValue, TextValue};
use slots::{BoolWidth, IntWidth};
use std::cmp::Ordering;

/// The order that sorts a Table's rows by its column named `key`, ascending
/// or `descending`: the index of each row, the first first (a column of
/// integers, which `OpGatherElements` gathers each column by). Stable: rows
/// of equal keys keep their order. The key is read as the frame runs, so
/// naming another column sorts again with no recompile.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpSortOrder {
    pub label: Option<String>,
    /// Every column of the Table, any of which `key` may name.
    #[input_pins]
    pub columns: Vec<NamedColumn>,
    pub key: InputPin<DtyText>,
    pub descending: InputPin<DtyBool>,
}

/// A column of a Table, and its id.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct NamedColumn {
    pub id: String,
    pub column: UntypedInputPin,
}

/// A whole Table sorted is slow work: a job.
impl ExecuteJob for OpSortOrder {
    fn job(&self, ctx: &mut GpuContext) -> Result<Job> {
        let TextValue(key) = ctx.resolve(&self.key)?;
        let BoolValue(descending) = ctx.resolve(&self.descending)?;
        let Some(named) = self.columns.iter().find(|named| named.id == key) else {
            let ids: Vec<&str> = self.columns.iter().map(|named| named.id.as_str()).collect();
            return Err(
                user_error!("the Table has no column `{key}` to sort its rows by")
                    .fix(format!("name one of its columns: {}", ids.join(", "))),
            );
        };
        let column = match ctx.resolve_data(named.column.from)? {
            Data::Buffer(column) => column,
            other => {
                return Err(internal_error!(
                    "rows are sorted by a {}, not a column",
                    <&str>::from(&other)
                ));
            }
        };
        let output_key = ctx.output_key(0);
        Ok(Job {
            name: ctx.op_label()?.to_owned(),
            lane: JobLane::Cpu,
            run: Box::new(move || {
                let order = sort_order(&column, descending)
                    .with_context(|| format!("sorting the rows by `{key}`"))?;
                Ok(vec![Data::Buffer(BufferData::from_cpu(output_key, order))])
            }),
        })
    }
}

/// The index of each element of `column` in the order that sorts it, the
/// first first, `descending` or not, elements of equal keys in their order.
/// A user error on a column of what has no order (a vector, a colour).
pub fn sort_order(column: &BufferData, descending: bool) -> Result<Vec<i64>> {
    let order = match column.encoding() {
        Encoding::Number(FloatWidth::F64) => {
            order_of(column.elements::<f64>()?, descending, f64::total_cmp)
        }
        Encoding::Number(FloatWidth::F32) => {
            order_of(column.elements::<f32>()?, descending, f32::total_cmp)
        }
        Encoding::Integer(IntWidth::I64) => {
            order_of(column.elements::<i64>()?, descending, Ord::cmp)
        }
        Encoding::Integer(IntWidth::I32) => {
            order_of(column.elements::<i32>()?, descending, Ord::cmp)
        }
        Encoding::Integer(IntWidth::U32) => {
            order_of(column.elements::<u32>()?, descending, Ord::cmp)
        }
        Encoding::Bool(BoolWidth::Native) => {
            order_of(column.elements::<BoolByte>()?, descending, |a, b| {
                a.get().cmp(&b.get())
            })
        }
        Encoding::Text => {
            let texts: Vec<&str> = column.texts()?.iter().collect();
            order_of(&texts, descending, Ord::cmp)
        }
        encoding => {
            return Err(user_error!(
                "a column of {:?} has no order to sort rows by",
                encoding.kind()
            )
            .fix("sort by a column of numbers, whole numbers, texts or truth values"));
        }
    };
    order
        .into_iter()
        .map(|index| i64::try_from(index).internal_context("a row index past an i64"))
        .collect()
}

/// The index of each of `keys` in the order `compare` sorts them, stably.
fn order_of<T>(keys: &[T], descending: bool, compare: impl Fn(&T, &T) -> Ordering) -> Vec<usize> {
    let mut order: Vec<(usize, &T)> = keys.iter().enumerate().collect();
    order.sort_by(|(_, a), (_, b)| {
        let ordering = compare(a, b);
        match descending {
            true => ordering.reverse(),
            false => ordering,
        }
    });
    order.into_iter().map(|(index, _)| index).collect()
}

impl OpTraits for OpSortOrder {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Sorting a whole Table is slow work, which never runs inside the frame.
    #[test]
    fn a_sort_runs_as_a_job() {
        let pin = |index| Operand::Parameter(index);
        let sort = OpSortOrder {
            label: None,
            columns: vec![NamedColumn {
                id: "x".to_owned(),
                column: UntypedInputPin { from: pin(0) },
            }],
            key: InputPin::new(pin(1)),
            descending: InputPin::new(pin(2)),
        };
        assert!(Operation::SortOrder(sort).is_job());
    }

    /// Equal keys keep their rows' order, ascending and descending alike.
    #[test]
    fn a_sort_is_stable() {
        let keys = BufferData::from_cpu(Key::of(&0u8), vec![2i64, 1, 2, 0, 1]);
        assert_eq!(sort_order(&keys, false).unwrap(), [3, 1, 4, 0, 2]);
        assert_eq!(sort_order(&keys, true).unwrap(), [0, 2, 1, 4, 3]);
    }

    #[test]
    fn numbers_texts_and_truth_values_have_an_order() {
        let numbers = BufferData::from_cpu(Key::of(&0u8), vec![0.5f64, -1.0, 3.0]);
        assert_eq!(sort_order(&numbers, true).unwrap(), [2, 0, 1]);
        let texts = BufferData::from_texts(
            Key::of(&1u8),
            ["moon", "comet", "sun"].into_iter().collect(),
        );
        assert_eq!(sort_order(&texts, false).unwrap(), [1, 0, 2]);
        let truths = BufferData::from_cpu(
            Key::of(&2u8),
            vec![BoolByte::from(true), BoolByte::from(false)],
        );
        assert_eq!(sort_order(&truths, false).unwrap(), [1, 0]);
    }

    #[test]
    fn a_column_of_vectors_has_no_order() {
        let vectors = BufferData::from_cpu(Key::of(&0u8), vec![[0.0f64, 1.0]]);
        let error = sort_order(&vectors, false).unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::User);
    }
}
