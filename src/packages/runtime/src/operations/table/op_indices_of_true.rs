use crate::prelude::*;

/// The index of each true element of a column of truth values, in order: the
/// rows a Filter keeps, which `OpGatherElements` gathers each column by.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpIndicesOfTrue {
    pub label: Option<String>,
    pub mask: InputPin<DtyBuffer<DtyBool>>,
}

impl Execute for OpIndicesOfTrue {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let mask = ctx.resolve(&self.mask)?;
        Ok(ExecuteOutcome::Ready(vec![Data::Buffer(
            BufferData::from_cpu(ctx.output_key(0), indices_of_true(&mask)?),
        )]))
    }
}

/// The index of each true element of `mask`, in order.
pub fn indices_of_true(mask: &BufferData) -> Result<Vec<i64>> {
    mask.elements::<BoolByte>()?
        .iter()
        .enumerate()
        .filter(|(_, element)| element.get())
        .map(|(index, _)| i64::try_from(index).internal_context("a row index past an i64"))
        .collect()
}

impl OpTraits for OpIndicesOfTrue {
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

    #[test]
    fn the_true_elements_are_kept_in_order() {
        let mask = BufferData::from_cpu(
            Key::of(&0u8),
            [false, true, true, false, true]
                .map(BoolByte::from)
                .to_vec(),
        );
        assert_eq!(indices_of_true(&mask).unwrap(), [1, 2, 4]);
    }
}
