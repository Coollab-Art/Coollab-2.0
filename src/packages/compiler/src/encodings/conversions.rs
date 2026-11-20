use super::produced::{ProducedEncodings, produced_encoding};
use crate::ir::{DtnConstant, DtnConvertImage, IrGraph, output_spec};
use crate::pin::{InputPinView, IntoOutputPin, OutputPin, OutputPinAddress, TypedAtConstruction};
use slots::prelude::{ColorValue, ImageEncodingValue};
use slots::{
    Accepts, AlphaRemoval, Encoding, EncodingConversion, Shape, SimpleType, SlotType, TypeKind,
};
use utils::{OptionExt, Result, internal_error, unsupported_error};

/// A conversion to insert before an input.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct PendingConversion {
    from: OutputPinAddress,
    conversion: ImageConversion,
}

/// How an image input reads an image it does not accept as it is.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(crate) struct ImageConversion {
    /// The encoding it is converted to.
    pub(crate) target: Encoding,
    /// Passed through as they are: an image known only at runtime may already
    /// be in another encoding the input accepts.
    pub(crate) also_accepted: Vec<Encoding>,
    /// How it loses its alpha for a `target` without, as the input declares
    /// (`Accepts::alpha_removal`).
    pub(crate) alpha_removal: AlphaRemoval,
}

pub(super) fn add_conversion(
    graph: &mut IrGraph,
    pending: &PendingConversion,
) -> Result<OutputPin<TypedAtConstruction>> {
    let image = OutputPin::new_typed(
        pending.from,
        output_spec(&graph.nodes, pending.from)?.data_type,
    );
    let target = graph.add_atomic(DtnConstant::new(ImageEncodingValue(
        pending.conversion.target,
    )));
    let image_type = image.data_type();
    let mut conversion = DtnConvertImage::new();
    conversion.image.connect_dyn(image)?;
    conversion.target.connect(target);
    conversion.also_accepted = pending.conversion.also_accepted.clone();
    conversion.alpha_removal = pending.conversion.alpha_removal;
    // An encoding conversion keeps the type of what it converts.
    if let Some(simple) = image_type.as_slot().and_then(SlotType::as_simple) {
        conversion.output_type = simple.clone();
    }
    Ok(graph.add_atomic(conversion).into_output_pin())
}

/// The conversion `pin` needs (`leaf_conversion`).
pub(super) fn pending_conversion_of(
    graph: &IrGraph,
    known: &mut ProducedEncodings,
    pin: &dyn InputPinView,
) -> Result<Option<PendingConversion>> {
    // A Bundle's parts are rebuilt into simple pins first
    // (`rebundle_per_member`).
    let (Some(accepts), Some(from)) = (pin.root_accepts(), pin.from()) else {
        return Ok(None);
    };
    let Some(simple) = pin
        .data_type()
        .as_slot()
        .and_then(|slot_type| slot_type.as_simple().cloned())
    else {
        return Ok(None);
    };
    let conversion = leaf_conversion(&simple, accepts, pin.name(), || {
        produced_encoding(graph, known, from)
    })?;
    Ok(conversion.map(|conversion| PendingConversion { from, conversion }))
}

/// The conversion `pin`, which shares its encoding with `leader`
/// (`SimpleInput::same_encoding_as`), needs: to what `leader` receives once
/// converted, so the two agree - a blend's two layers. Only an image's
/// encoding can disagree; what `leader` receives must be known when
/// compiling, and accepted by `pin`.
pub(super) fn pending_conversion_to_leader(
    graph: &IrGraph,
    known: &mut ProducedEncodings,
    pin: &dyn InputPinView,
    leader: &dyn InputPinView,
) -> Result<Option<PendingConversion>> {
    let is_image =
        |pin: &dyn InputPinView| pin.data_type().as_slot().is_some_and(SlotType::is_image);
    if !is_image(pin) || !is_image(leader) {
        return pending_conversion_of(graph, known, pin);
    }
    let (Some(from), Some(leader_from)) = (pin.from(), leader.from()) else {
        return Ok(None);
    };
    let agreed = match pending_conversion_of(graph, known, leader)? {
        Some(PendingConversion { conversion, .. }) if conversion.also_accepted.is_empty() => {
            Some(conversion.target)
        }
        Some(_) => None,
        None => produced_encoding(graph, known, leader_from)?,
    };
    let Some(agreed) = agreed else {
        return Err(unsupported_error!(
            "agreeing `{}` on the encoding of `{}`, known only at runtime",
            pin.name(),
            leader.name()
        ));
    };
    let accepts = pin
        .root_accepts()
        .with_internal_context(|| format!("the image `{}` accepts nothing", pin.name()))?;
    if accepts.conversion(&agreed.kind(), Some(&agreed)) != EncodingConversion::Accepted {
        return Err(internal_error!(
            "`{}` shares the encoding of `{}`, {agreed:?}, which it does not accept",
            pin.name(),
            leader.name()
        ));
    }
    let produced = produced_encoding(graph, known, from)?;
    if produced.is_some_and(|produced| produced.holds_as(&agreed)) {
        return Ok(None);
    }
    Ok(Some(PendingConversion {
        from,
        conversion: ImageConversion {
            target: agreed,
            also_accepted: Vec::new(),
            alpha_removal: accepts.alpha_removal(),
        },
    }))
}

/// The conversion an input of `simple` accepting `accepts`, named `name`,
/// needs when it reads an image in an encoding it does not accept
/// (`image_conversion`), the one of what feeds it being
/// `produced_encoding`. A colour value carries no encoding at runtime, so one
/// asked in another space, or premultiplied, is refused; one asked without
/// alpha is composited over black where a uniform is written, the only way
/// a value loses its alpha.
pub(super) fn leaf_conversion(
    simple: &SimpleType,
    accepts: &Accepts,
    name: &str,
    produced_encoding: impl FnOnce() -> Result<Option<Encoding>>,
) -> Result<Option<ImageConversion>> {
    let kind = simple.kind();
    if simple.shape() == Shape::Image {
        return image_conversion(kind, accepts, name, produced_encoding()?.as_ref());
    }
    if !kind.is_color() {
        return Ok(None);
    }
    match accepts.conversion(kind, Some(&ColorValue::ENCODING)) {
        // A value's width narrows, and its alpha is composited over black,
        // at a uniform's write, nowhere else.
        EncodingConversion::To(target)
            if ColorValue::ENCODING.color_space() != target.color_space()
                || (ColorValue::ENCODING.alpha() != target.alpha() && target.has_alpha()) =>
        {
            Err(unsupported_error!(
                "converting a colour value from {:?} to {target:?}",
                ColorValue::ENCODING
            ))
        }
        // TODO(Color) a value without alpha of its own, or a wire policy
        // (an `OpConvert` whose alpha step is `AlphaRemoval::Drop`), would
        // carry the drop to the uniform's write.
        EncodingConversion::To(_) if accepts.alpha_removal() == AlphaRemoval::Drop => Err(
            unsupported_error!("dropping the alpha of a colour value at the input `{name}`"),
        ),
        EncodingConversion::Accepted | EncodingConversion::To(_) => Ok(None),
        EncodingConversion::AtRuntime => Err(unsupported_error!(
            "a colour value whose encoding is another input's"
        )),
    }
}

/// The conversion an image input named `name` accepting `accepts` needs when
/// what arrives - an image of `produced_kind` in `produced`, `None` when
/// known only at runtime - is not accepted; `None` when it is. The input
/// reads images of its accepted encodings' kind (a colour of what arrives'
/// range for one accepted part by part): an image of another kind is our
/// wiring bug.
pub(crate) fn image_conversion(
    produced_kind: &TypeKind,
    accepts: &Accepts,
    name: &str,
    produced: Option<&Encoding>,
) -> Result<Option<ImageConversion>> {
    // A colour accepted part by part is read in the range of what arrives:
    // an SDR colour, which 8 bits hold, where one arrives, though every IR
    // image pin is typed a colour of any range (`DtyImage`).
    let kind = match (accepts, produced) {
        (Accepts::List(listed), _) => listed.first().map_or(*produced_kind, Encoding::kind),
        (Accepts::Color(_), Some(produced)) if produced.kind().is_color() => produced.kind(),
        (Accepts::Color(_), _) if produced_kind.is_color() => *produced_kind,
        (Accepts::Color(_), _) => TypeKind::Color,
    };
    if let Some(produced) = produced
        && produced.kind() != kind
        && !(produced.kind().is_color() && kind.is_color())
    {
        return Err(internal_error!(
            "the input `{name}` reads images of {kind:?}, but receives one of {:?}",
            produced.kind()
        ));
    }
    let (target, also_accepted) = match accepts.conversion(&kind, produced) {
        EncodingConversion::Accepted => return Ok(None),
        EncodingConversion::To(target) => (target, Vec::new()),
        EncodingConversion::AtRuntime => match accepts.listed(&kind) {
            Some(listed) => {
                let (&best, others) = listed.split_first().with_internal_context(|| {
                    format!("the input `{name}` accepts no {kind:?} encoding")
                })?;
                let mut also_accepted = others.to_vec();
                // What arrives may be an SDR colour, which passes in an
                // encoding of its own range, 8 bits included.
                if let (Accepts::Color(_), TypeKind::Color) = (accepts, kind) {
                    also_accepted.extend(accepts.listed(&TypeKind::SdrColor).unwrap_or_default());
                }
                (best, also_accepted)
            }
            None => {
                return Err(unsupported_error!(
                    "an input whose encoding is another input's"
                ));
            }
        },
    };
    Ok(Some(ImageConversion {
        target,
        also_accepted,
        alpha_removal: accepts.alpha_removal(),
    }))
}
