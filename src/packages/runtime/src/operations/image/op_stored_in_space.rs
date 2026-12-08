use crate::prelude::*;
use slots::prelude::{ImageStorageValue, Value};
use slots::{CodeEncoding, Format};

/// How an image of colours in `encoding`, a space known only at runtime, is stored in `format`:
/// in the space of the `ColorSpace` option `space` holds. What a pass drawing a function in the
/// space it computes in renders into, so what it computes is stored as it is.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpStoredInSpace {
    pub space: InputPin<DtyEnum>,
    pub encoding: CodeEncoding,
    pub format: Format,
}

impl Execute for OpStoredInSpace {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let space = ctx.resolve(&self.space)?.as_int();
        let encoding = space
            .and_then(|space| self.encoding.in_option(space))
            .with_internal_context(|| {
                format!("storing colours in the space of option {space:?}")
            })?;
        Ok(ExecuteOutcome::Ready(vec![Data::Value(
            Value::ImageStorage(ImageStorageValue(Stored::new(encoding, self.format)?)),
        )]))
    }
}

impl OpTraits for OpStoredInSpace {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        // Keyed by what it gives, as `OpJoinImageStorage`: what reads it runs again only when the
        // space changes.
        keying: Keying::Kind(|_| KeyKind::Output),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
