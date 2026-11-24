use crate::NodeId;
use crate::prelude::*;
use slots::prelude::ImageEncodingValue;
use slots::{BoundReading, ColorLosses};
use utils::{Error, user_error};

/// `image` in the `target` encoding and, `fitted`, at its size, placed and
/// filtered as it says: itself when it already is both
/// (`ImageData::converted_to`, `ImageData::resampled`), what `target` can't
/// hold lost as `losses` says. A wire's conversion is applied per pixel in
/// the same blit: its alpha step is `losses`', then `reading`, read with the
/// image's own encoding (`ImageData::read_as`).
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpConvertImage {
    pub image: InputPin<DtyAnyImage>,
    pub target: InputPin<DtyImageEncoding>,
    /// What else passes through as it is: the other encodings its reader
    /// accepts. Only when not `fitted`, and reading nothing at runtime.
    pub also_accepted: Vec<Encoding>,
    pub losses: ColorLosses,
    pub reading: BoundReading,
    #[input_pins]
    pub fitted: Option<FitTo>,
    /// Who to warn when it clamps a `Color` past 1 into `target`: only for an
    /// image whose encoding was known only at runtime, read by a reader in
    /// [0, 1] by its storage alone (`ClampReason::Storage`). A clamp the
    /// compiler saw was warned of when compiling.
    pub warns_of_clamp: Option<ClampedReading>,
}

/// The size an image is fitted to, and how.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct FitTo {
    pub target_size: InputPin<DtyImageSize>,
    pub behaviour: ResizeBehaviour,
}

/// A reading clamping a `Color` past 1 by its storage alone, which loses
/// what the image held there: the reader named in its warning, which the
/// compiler gives when it sees the clamp, and a conversion when only the
/// image's data says it (`OpConvertImage::warns_of_clamp`). See
/// `271-Color and Radiance.md`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ClampedReading {
    /// The reader's label, if it has one.
    pub reader: Option<String>,
    /// The input it reads the image through.
    pub input: String,
    /// The label of what made the image, if it has one.
    pub producer: Option<String>,
    /// The UiNode that placed the reader, if one did.
    pub placed_by: Option<NodeId>,
}

impl ClampedReading {
    pub fn warning(&self) -> Error {
        let named =
            |label: &Option<String>| label.as_ref().map_or("a node".to_owned(), |label| format!("'{label}'"));
        let (reader, producer) = (named(&self.reader), named(&self.producer));
        let warning = user_error!(
            "{reader} reads its '{}' in 8 bits or as [0, 1]: what {producer} makes past 1 is clamped",
            self.input
        )
        .fix(format!(
            "bring what {producer} makes into [0, 1] first, or read it where floats are kept"
        ));
        match self.placed_by {
            Some(node) => warning.attach(node),
            None => warning,
        }
    }
}

impl Execute for OpConvertImage {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let image = ctx.resolve(&self.image)?;
        let ImageEncodingValue(target) = ctx.resolve(&self.target)?;
        let key = ctx.output_key(0);
        let fitted = match &self.fitted {
            Some(fitted) => Some((ctx.resolve(&fitted.target_size)?.0, fitted.behaviour)),
            None => None,
        };
        let reading = TexelReading::new(&self.reading, image.encoding())?;
        let passes_through = reading == TexelReading::default()
            && fitted.is_none()
            && (self.also_accepted.iter()).any(|accepted| image.encoding().holds_as(accepted));
        if let Some(clamped) = &self.warns_of_clamp {
            let clamps = !passes_through
                && self.losses.radiance.is_none()
                && image.encoding().is_clamped_into(&target);
            warn_of_clamp(ctx, clamped, clamps)?;
        }
        if passes_through {
            return Ok(ExecuteOutcome::Ready(vec![Data::Image(image)]));
        }
        let converted = if reading != TexelReading::default() {
            image.read_as(
                &target,
                self.losses,
                reading,
                fitted,
                key,
                &mut ctx.frame_context(),
            )?
        } else {
            match fitted {
                Some((target_size, behaviour)) => image.resampled(
                    target_size,
                    behaviour,
                    &target,
                    self.losses,
                    key,
                    &mut ctx.frame_context(),
                )?,
                None => image.converted_to(&target, self.losses, key, &mut ctx.frame_context())?,
            }
        };
        Ok(ExecuteOutcome::Ready(vec![Data::Image(converted)]))
    }
}

/// Warns of `clamped` while the conversion `clamps`, once: the warning it
/// got the first time is given again, unchanged, while its image keeps
/// overshooting, so it stays on the output as long as its cause, and is
/// forgotten once the image fits (as `op_uniform_buffer.rs` warns of an
/// integer).
fn warn_of_clamp(ctx: &mut GpuContext, clamped: &ClampedReading, clamps: bool) -> Result<()> {
    ctx.with_op_memory(|warned: &mut Option<Error>, ctx| {
        if !clamps {
            *warned = None;
            return Ok(());
        }
        let warning = warned.get_or_insert_with(|| clamped.warning());
        ctx.warn(warning.clone());
        Ok(())
    })
}

impl OpTraits for OpConvertImage {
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
