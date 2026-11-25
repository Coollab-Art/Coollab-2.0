use crate::prelude::*;

/// `values` sorted by `keys` on the GPU, stably (`sorted_by_keys`): each
/// key a word of each buffer of `keys`, the most significant first, so
/// (cell, element id) sorts by cell, then by element id. Its outputs are
/// each key word sorted, then the values, as many as `values` counts - on
/// the CPU or on the GPU, which it keeps. Unlike `OpSortOrder`, which says
/// in which order a Table's rows go, it moves the keys and values
/// themselves, the payload a value: a slot, an index.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpSortByKeys {
    pub keys: Vec<InputPin<DtyBuffer<DtyInteger>>>,
    pub values: InputPin<DtyBuffer<DtyInteger>>,
}

impl Execute for OpSortByKeys {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let keys = self
            .keys
            .iter()
            .map(|pin| ctx.take(pin))
            .collect::<Result<Vec<_>>>()?;
        let values = ctx.take(&self.values)?;
        let output_keys: Vec<Key> = (0..=keys.len())
            .map(|index| ctx.output_key(index))
            .collect();
        let (keys, values) = sorted_by_keys(keys, values, &output_keys, &mut ctx.frame_context())?;
        Ok(ExecuteOutcome::Ready(
            keys.into_iter().chain([values]).map(Data::Buffer).collect(),
        ))
    }
}

impl OpTraits for OpSortByKeys {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
