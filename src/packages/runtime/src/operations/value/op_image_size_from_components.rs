use crate::prelude::*;
use utils::ImageSize;
use values::prelude::*;

/// A dimension outside `ImageSize`'s valid range is a user error, surfaced
/// rather than clamped - the pins carry a `min` so the editor won't offer one.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpImageSizeFromComponents {
    pub label: Option<String>,
    pub width: InputPin<DtyInt>,
    pub height: InputPin<DtyInt>,
}

impl Execute for OpImageSizeFromComponents {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let resolve = |pin: &InputPin<DtyInt>, name: &str| -> Result<u32> {
            let component = ctx.resolve(pin)?;
            // The pin is a signed 64-bit `Int`, so it can hold values no image
            // dimension can; `ImageSize::new` only sees the ones that fit.
            u32::try_from(component.0).map_err(|_| {
                user_error!(
                    "image {name} is {}, which is not a valid dimension",
                    component.0
                )
                .fix(format!("set the {name} to a positive number of pixels"))
            })
        };
        let size = ImageSize::new(
            resolve(&self.width, "width")?,
            resolve(&self.height, "height")?,
        )?;
        Ok(ExecuteOutcome::Ready(vec![Data::Value(Value::ImageSize(
            ImageSizeValue(size),
        ))]))
    }
}

impl OpTraits for OpImageSizeFromComponents {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        key_kind: |_| KeyKind::Pure,
        config_key: |op, _| Ok(Key::of(op)),
        call_slots: |_, _| Ok(CallSlots::None),
        predicted_calls: |_, _, _| Ok(PredictedCalls::Known(Vec::new())),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
