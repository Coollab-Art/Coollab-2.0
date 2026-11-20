use crate::prelude::*;

/// The first `count` elements of a buffer of any kind - a Table's column -
/// all of them when it has fewer, none for a negative count
/// (`BufferData::first`).
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpKeepFirstElements {
    pub label: Option<String>,
    pub buffer: InputPin<DtyAnyBuffer>,
    pub count: InputPin<DtyInteger>,
}

impl Execute for OpKeepFirstElements {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let count = usize::try_from(ctx.resolve(&self.count)?.0).unwrap_or(0);
        let kept = ctx
            .resolve(&self.buffer)?
            .first_elements(ctx.output_key(0), count)?;
        Ok(ExecuteOutcome::Ready(vec![Data::Buffer(kept)]))
    }
}

impl OpTraits for OpKeepFirstElements {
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
