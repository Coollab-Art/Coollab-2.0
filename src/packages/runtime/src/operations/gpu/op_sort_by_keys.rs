use crate::prelude::*;

/// `values` sorted by `keys` on the GPU, stably (`sorted_by_keys`). Unlike
/// `OpSortOrder`, which says in which order a Table's rows go, it moves the
/// values themselves, a value being the payload: a slot, an index. Its
/// outputs are each key word whose `output` is `Sorted`, then the values.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpSortByKeys {
    /// The most significant first.
    #[input_pins]
    pub keys: Vec<SortKeyWord>,
    pub values: InputPin<DtyBuffer<DtyInteger>>,
}

/// A word of the keys an `OpSortByKeys` sorts by.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct SortKeyWord {
    pub key: InputPin<DtyBuffer<DtyInteger>>,
    pub bits: KeyBits,
    pub output: KeyWordOutput,
}

impl Execute for OpSortByKeys {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let mut outputs = 0;
        let mut keys = Vec::with_capacity(self.keys.len());
        for word in &self.keys {
            let output_cache_key = match word.output {
                KeyWordOutput::Returned => {
                    outputs += 1;
                    Some(ctx.output_key(outputs - 1))
                }
                KeyWordOutput::Omitted => None,
            };
            keys.push(KeyWord {
                buffer: ctx.take(&word.key)?,
                bits: word.bits,
                output_cache_key,
            });
        }
        let values = (ctx.take(&self.values)?, ctx.output_key(outputs));
        let (keys, values) = sorted_by_keys(keys, values, &mut ctx.frame_context())?;
        Ok(ExecuteOutcome::Ready(
            keys.into_iter().chain([values]).map(Data::Buffer).collect(),
        ))
    }
}

impl OpTraits for OpSortByKeys {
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
