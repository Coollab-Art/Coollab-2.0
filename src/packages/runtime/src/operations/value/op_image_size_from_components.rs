use crate::prelude::*;
use slots::prelude::*;
use utils::ImageSize;

/// A dimension outside `ImageSize`'s valid range is a user error, surfaced
/// rather than clamped - the pins carry a `min` so the editor won't offer one.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpImageSizeFromComponents {
    pub width: InputPin<DtyInteger>,
    pub height: InputPin<DtyInteger>,
}

impl Execute for OpImageSizeFromComponents {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        #[expect(
            clippy::map_err_ignore,
            reason = "a TryFromIntError says only that the number did not fit, which ours says with it"
        )]
        let resolve = |pin: &InputPin<DtyInteger>, name: &str| -> Result<u32> {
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
        makes_device_objects: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
