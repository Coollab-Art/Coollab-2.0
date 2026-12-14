use crate::prelude::*;

/// The average of columns of samples, in F32: what one listener hears of several speakers. The
/// columns are aligned on their last sample, as an audio window is, a shorter one silent before
/// its first.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpDownmix {
    pub columns: Vec<InputPin<DtyBuffer<DtyNumber>>>,
}

impl Execute for OpDownmix {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let buffers = (self.columns.iter())
            .map(|column| ctx.resolve(column))
            .collect::<Result<Vec<_>>>()?;
        let columns = (buffers.iter())
            .map(|buffer| buffer.elements::<f32>())
            .collect::<Result<Vec<_>>>()?;
        Ok(ExecuteOutcome::Ready(vec![Data::Buffer(
            BufferData::from_cpu(ctx.output_key(0), downmixed(&columns)),
        )]))
    }
}

impl OpTraits for OpDownmix {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        unsupported: || None,
    };
}

/// The average of `columns`, as long as the longest, aligned on their ends.
fn downmixed(columns: &[&[f32]]) -> Vec<f32> {
    let length = columns.iter().map(|column| column.len()).max().unwrap_or(0);
    let mut sum = vec![0.0; length];
    for column in columns {
        let start = length - column.len();
        for (total, sample) in sum.iter_mut().skip(start).zip(column.iter()) {
            *total += sample;
        }
    }
    let count = columns.len().max(1) as f32;
    sum.iter_mut().for_each(|total| *total /= count);
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mono device feeds both channels: its downmix is what it gave.
    #[test]
    fn two_identical_columns_give_that_column() {
        let column = [0.5, -0.25, 1.0];
        assert_eq!(downmixed(&[&column, &column]), column);
    }

    #[test]
    fn two_columns_give_their_average() {
        assert_eq!(downmixed(&[&[1.0, 0.0], &[0.0, -1.0]]), [0.5, -0.5]);
    }

    #[test]
    fn a_shorter_column_is_silent_before_its_first_sample() {
        assert_eq!(downmixed(&[&[2.0, 2.0], &[2.0]]), [1.0, 2.0]);
        assert!(downmixed(&[]).is_empty());
    }
}
