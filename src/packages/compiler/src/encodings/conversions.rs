use super::produced::{ProducedEncodings, produced_encoding};
use crate::data_graph::DataNode;
use crate::ir::{DtnConstant, DtnConvertImage, IrGraph, output_spec};
use crate::pin::{InputPinView, IntoOutputPin, OutputPin, OutputPinAddress, TypedAtConstruction};
use slots::prelude::{ColorValue, ImageEncodingValue, RadianceValue};
use slots::{
    Accepts, AlphaRemoval, Encoding, EncodingConversion, InRange, Shape, SimpleType, SlotType,
    TypeKind,
};
use utils::{Error, OptionExt, Result, internal_error, unsupported_error, user_error};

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
    let held = match kind {
        TypeKind::Color => ColorValue::ENCODING,
        TypeKind::Radiance => RadianceValue::ENCODING,
        _ => return Ok(None),
    };
    match accepts.conversion(kind, Some(&held)) {
        // A value's width narrows - into [0, 1], into nits - and its alpha is
        // composited over black, at a uniform's write, nowhere else.
        EncodingConversion::To(target)
            if held.color_space() != target.color_space()
                || (held.alpha() != target.alpha() && target.has_alpha()) =>
        {
            Err(unsupported_error!(
                "converting a colour value from {held:?} to {target:?}"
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
/// reads images of its accepted encodings' kind (for a colour accepted part
/// by part, `read_kind`): an image of another kind is our wiring bug.
pub(crate) fn image_conversion(
    produced_kind: &TypeKind,
    accepts: &Accepts,
    name: &str,
    produced: Option<&Encoding>,
) -> Result<Option<ImageConversion>> {
    let kind = match (accepts, produced) {
        (Accepts::List(listed), _) => listed.first().map_or(*produced_kind, Encoding::kind),
        (Accepts::Color(_), Some(produced)) if produced.kind().is_color() => {
            read_kind(accepts, produced.kind())
        }
        (Accepts::Color(_), _) if produced_kind.is_color() => read_kind(accepts, *produced_kind),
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
            Some(mut accepted) => {
                // What arrives may be either colour kind, in range or not:
                // it is converted to the first encoding accepted that keeps
                // an overshoot, any other accepted passing as it is.
                let mut best = 0;
                if let (Accepts::Color(_), Some(other)) = (accepts, other_color_kind(kind)) {
                    for encoding in accepts.listed(&other).unwrap_or_default() {
                        if !accepted.contains(&encoding) {
                            accepted.push(encoding);
                        }
                    }
                    best = accepted
                        .iter()
                        .position(|encoding| !encoding.is_in_range())
                        .unwrap_or(0);
                }
                if best >= accepted.len() {
                    return Err(internal_error!(
                        "the input `{name}` accepts no {kind:?} encoding"
                    ));
                }
                let best = accepted.remove(best);
                (best, accepted)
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

/// The kind an input accepting colours part by part reads one of `kind` as:
/// its own, unless it lists no encoding of it (light, where only sRGB is
/// read) - then a display colour, which keeps light's numbers in a float
/// width. Every IR image pin is typed light (`DtyImage`), whatever arrives.
fn read_kind(accepts: &Accepts, kind: TypeKind) -> TypeKind {
    match accepts.listed(&kind) {
        Some(listed) if listed.is_empty() => TypeKind::Color,
        Some(_) | None => kind,
    }
}

/// The colour kind that is not `kind`, for a colour.
fn other_color_kind(kind: TypeKind) -> Option<TypeKind> {
    match kind {
        TypeKind::Color => Some(TypeKind::Radiance),
        TypeKind::Radiance => Some(TypeKind::Color),
        _ => None,
    }
}

/// The warning `pending`, before `pin`, deserves: an overshoot - a display
/// colour past 1, or light - clamped into a reader in [0, 1] only by its
/// storage (`InRange::Storage`), which loses what it held. One whose effect
/// needs [0, 1], or a sink, asks the clamp: silent. See
/// `271-Color and Radiance.md`.
pub(super) fn clamp_warning(
    graph: &IrGraph,
    known: &mut ProducedEncodings,
    reader: &dyn DataNode,
    pin: &dyn InputPinView,
    pending: &PendingConversion,
) -> Result<Option<Error>> {
    let Some(accepts) = pin.root_accepts() else {
        return Ok(None);
    };
    let target = &pending.conversion.target;
    let Some(produced) = produced_encoding(graph, known, pending.from)? else {
        return Ok(None);
    };
    let loses_an_overshoot = produced.kind().is_color()
        && !produced.is_in_range()
        && target.is_in_range()
        && accepts.in_range(&TypeKind::Color) == Some(InRange::Storage);
    if !loses_an_overshoot {
        return Ok(None);
    }
    let producer = graph
        .nodes
        .get(pending.from.node.0)
        .and_then(DataNode::label)
        .unwrap_or("a node");
    let reader = reader.label().unwrap_or("a node");
    Ok(Some(
        user_error!(
            "'{reader}' reads its '{}' in 8 bits or as [0, 1]: what '{producer}' makes past 1 is clamped",
            pin.name()
        )
        .fix(format!(
            "bring what '{producer}' makes into [0, 1] first, or read it where floats are kept"
        )),
    ))
}
