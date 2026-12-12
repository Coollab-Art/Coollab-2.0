use super::row_pairing::row_index;
use crate::jobs::{Job, JobLane, JobSuccession, JobWork};
use crate::prelude::*;
use slots::prelude::{BoolValue, TextValue};
use std::cmp::Ordering;

/// The order that sorts a Table's rows by its column named `key`, ascending
/// or `descending`: the index of each row, the first first (a column of
/// integers, which `OpGatherElements` gathers each column by). Stable: rows
/// of equal keys keep their order. The key is read as the frame runs, so
/// naming another column sorts again with no recompile.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpSortOrder {
    /// Every column of the Table, any of which `key` may name.
    #[input_pins]
    pub columns: Vec<NamedColumn>,
    pub key: InputPin<DtyText>,
    pub descending: InputPin<DtyBool>,
    pub runs: SortRuns,
}

/// Where a sort runs: what the compiler knows of the Table's size decides it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SortRuns {
    /// Within the frame, for a Table small by nature - the keys of a colour ramp, which a user
    /// places by hand - whose readers then never wait a frame for its order.
    InFrame,
    /// In a job, for a Table of any size - a CSV's - which would drop frames sorted in the frame.
    InBackground,
}

/// A column of a Table, and its id.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct NamedColumn {
    pub id: String,
    pub column: InputPin<DtyAnyBuffer>,
}

/// A small Table sorted in the frame (`SortRuns::InFrame`).
impl Execute for OpSortOrder {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let (key, column, descending) = self.resolve_key_column(ctx)?;
        let order = sort_order(&column, descending)
            .with_context(|| format!("sorting the rows by `{key}`"))?;
        Ok(ExecuteOutcome::Ready(vec![Data::Buffer(
            BufferData::from_cpu(ctx.output_key(0), order),
        )]))
    }
}

/// A Table of any size sorted is slow work: a job (`SortRuns::InBackground`).
impl ExecuteJob for OpSortOrder {
    fn job(&self, ctx: &mut GpuContext) -> Result<Job> {
        let (key, column, descending) = self.resolve_key_column(ctx)?;
        let output_key = ctx.output_key(0);
        Ok(Job {
            name: ctx.op_label()?.to_owned(),
            lane: JobLane::Cpu,
            work: JobWork::Compute(Box::new(move || {
                let order = sort_order(&column, descending)
                    .with_context(|| format!("sorting the rows by `{key}`"))?;
                Ok(vec![Data::Buffer(BufferData::from_cpu(output_key, order))])
            })),
        })
    }

    fn succession(&self) -> JobSuccession {
        JobSuccession::StartAtOnce
    }
}

impl OpSortOrder {
    /// The name of the column sorted by, that column, and whether descending.
    fn resolve_key_column(&self, ctx: &mut GpuContext) -> Result<(String, BufferData, bool)> {
        let TextValue(key) = ctx.resolve(&self.key)?;
        let BoolValue(descending) = ctx.resolve(&self.descending)?;
        let Some(named) = self.columns.iter().find(|named| named.id == key) else {
            let ids: Vec<&str> = self.columns.iter().map(|named| named.id.as_str()).collect();
            return Err(
                user_error!("the Table has no column `{key}` to sort its rows by")
                    .fix(format!("name one of its columns: {}", ids.join(", "))),
            );
        };
        let column = ctx.resolve(&named.column)?;
        Ok((key, column, descending))
    }
}

/// The index of each element of `column` in the order that sorts it, the
/// first first, `descending` or not, elements of equal keys in their order.
/// A user error on a column of what has no order (a vector, a colour).
pub fn sort_order(column: &BufferData, descending: bool) -> Result<Vec<i64>> {
    match column.held() {
        Held::Stored(Stored::NUMBER_F64) => {
            order_of(column.elements::<f64>()?, descending, f64::total_cmp)
        }
        Held::Stored(Stored::NUMBER_F32) => {
            order_of(column.elements::<f32>()?, descending, f32::total_cmp)
        }
        Held::Stored(Stored::INTEGER_I64) => {
            order_of(column.elements::<i64>()?, descending, Ord::cmp)
        }
        Held::Stored(Stored::INTEGER_I32) => {
            order_of(column.elements::<i32>()?, descending, Ord::cmp)
        }
        Held::Stored(Stored::INTEGER_U32) => {
            order_of(column.elements::<u32>()?, descending, Ord::cmp)
        }
        Held::Stored(Stored::BOOL_U8) => {
            order_of(column.elements::<BoolByte>()?, descending, |a, b| {
                a.get().cmp(&b.get())
            })
        }
        Held::Value(Encoding::Text) => {
            let texts: Vec<&str> = column.texts()?.iter().collect();
            order_of(&texts, descending, Ord::cmp)
        }
        held => Err(user_error!(
            "a column of {:?} has no order to sort rows by",
            held.value_type()
        )
        .fix("sort by a column of numbers, whole numbers, texts or truth values")),
    }
}

/// The index of each of `keys` in the order `compare` sorts them, stably.
fn order_of<T>(
    keys: &[T],
    descending: bool,
    compare: impl Fn(&T, &T) -> Ordering,
) -> Result<Vec<i64>> {
    let mut order: Vec<(usize, &T)> = keys.iter().enumerate().collect();
    order.sort_by(|(_, a), (_, b)| {
        let ordering = compare(a, b);
        if descending {
            ordering.reverse()
        } else {
            ordering
        }
    });
    order
        .into_iter()
        .map(|(index, _)| row_index(index))
        .collect()
}

impl OpTraits for OpSortOrder {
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

    /// Sorting a Table of any size is slow work, which never runs inside the frame; a small one's
    /// sort does, for its readers not to wait for it.
    #[test]
    fn only_a_sort_in_the_background_runs_as_a_job() {
        let pin = |index| Operand::Parameter(index);
        let sort = |runs| OpSortOrder {
            columns: vec![NamedColumn {
                id: "x".to_owned(),
                column: InputPin::new(pin(0)),
            }],
            key: InputPin::new(pin(1)),
            descending: InputPin::new(pin(2)),
            runs,
        };
        assert!(Operation::SortOrder(sort(SortRuns::InBackground)).is_job());
        assert!(!Operation::SortOrder(sort(SortRuns::InFrame)).is_job());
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
