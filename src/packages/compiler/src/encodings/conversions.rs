use super::produced::{ProducedEncodings, produced_encoding};
use crate::convert::target_of_reading;
use crate::data_graph::DataNode;
use crate::ir::{DtnConstant, DtnConvertImage, IrGraph, IrNode, output_spec};
use crate::pin::{InputPinView, IntoOutputPin, OutputPin, OutputPinAddress, TypedAtConstruction};
use runtime::operations::prelude::DataType;
use slots::prelude::{ColorValue, ImageEncodingValue, RadianceValue};
use slots::{
    Accepts, AlphaRemoval, BoundConversion, BoundReading, ClampReason, Encoding,
    EncodingConversion, Shape, SimpleType, SlotType, TypeKind,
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
    /// `Radiance` shown as a `Color`: the tonemap, else nothing.
    pub(crate) reading: BoundReading,
    /// Whether a display colour past 1 is clamped into `target`, in [0, 1]
    /// only by its storage (`ClampReason::Storage`): what it held is lost,
    /// which `clamp_warning` warns of.
    pub(crate) loses_an_overshoot: bool,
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
    let mut conversion = DtnConvertImage::new();
    conversion.image.connect_dyn(image)?;
    conversion.target.connect(target);
    conversion.also_accepted = pending.conversion.also_accepted.clone();
    conversion.alpha_removal = pending.conversion.alpha_removal;
    conversion.reading = pending.conversion.reading;
    // What it reads is of its target's kind, which the others its reader
    // accepts are too.
    conversion.output_type = SimpleType::storing(&pending.conversion.target, Shape::Image);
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
    let produced_kind = declared_kind(&output_spec(&graph.nodes, from)?.data_type);
    let conversion = leaf_conversion(&simple, accepts, pin.name(), produced_kind, || {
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
    let produced_kind =
        declared_kind(&output_spec(&graph.nodes, from)?.data_type).unwrap_or(agreed.kind());
    let reading = radiance_shown_as(&agreed.kind(), &produced_kind, produced.as_ref());
    Ok(Some(PendingConversion {
        from,
        conversion: ImageConversion {
            target: agreed,
            also_accepted: Vec::new(),
            alpha_removal: accepts.alpha_removal(),
            loses_an_overshoot: loses_an_overshoot(accepts, produced.as_ref(), &agreed, &reading),
            reading,
        },
    }))
}

/// The conversion an input of `simple` accepting `accepts`, named `name`,
/// needs when it reads an image in an encoding it does not accept
/// (`image_conversion`), what feeds it declaring images of `produced_kind`
/// (`None`: of the input's own) in `produced_encoding`. A colour value
/// carries no encoding at runtime, so one
/// asked in another space, or premultiplied, is refused; one asked without
/// alpha is composited over black where a uniform is written, the only way
/// a value loses its alpha.
pub(super) fn leaf_conversion(
    simple: &SimpleType,
    accepts: &Accepts,
    name: &str,
    produced_kind: Option<TypeKind>,
    produced_encoding: impl FnOnce() -> Result<Option<Encoding>>,
) -> Result<Option<ImageConversion>> {
    let kind = simple.kind();
    if simple.shape() == Shape::Image {
        return image_conversion(
            &produced_kind.unwrap_or(*kind),
            accepts,
            name,
            produced_encoding()?.as_ref(),
        );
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
/// what arrives - an image its producer declares of `produced_kind`, in
/// `produced`, `None` when known only at runtime - is not accepted; `None`
/// when it is. The input reads images of its accepted encodings' kind (for a
/// colour accepted part by part, `read_kind`, of the kind its encoding holds
/// when known, else of the kind declared): an image of another kind is our
/// wiring bug. `Radiance` read where `Color` is is shown through the
/// tonemap, as a wire reads it by default (`271-Color and Radiance.md`).
pub(crate) fn image_conversion(
    produced_kind: &TypeKind,
    accepts: &Accepts,
    name: &str,
    produced: Option<&Encoding>,
) -> Result<Option<ImageConversion>> {
    let held_kind = produced.map_or(*produced_kind, Encoding::kind);
    let kind = match accepts {
        Accepts::List(listed) => listed.first().map_or(*produced_kind, Encoding::kind),
        Accepts::Color(_) if held_kind.is_color() => read_kind(accepts, held_kind),
        Accepts::Color(_) => TypeKind::Color,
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
    let reading = radiance_shown_as(&kind, produced_kind, produced);
    let (target, also_accepted) = if reading != BoundReading::default() && produced.is_some() {
        let listed = accepts.listed(&kind).with_internal_context(|| {
            format!("the input `{name}` reads `Radiance` whose encoding is another input's")
        })?;
        // What the tonemap yields is in [0, 1]: the first accepted holds it.
        let shown = listed
            .first()
            .with_internal_context(|| format!("the input `{name}` accepts no {kind:?}"))?;
        (target_of_reading(*shown, &reading), Vec::new())
    } else {
        match accepts.conversion(&kind, produced) {
            EncodingConversion::Accepted => return Ok(None),
            EncodingConversion::To(target) => (target, Vec::new()),
            EncodingConversion::AtRuntime => runtime_target(accepts, kind, produced_kind, name)?,
        }
    };
    Ok(Some(ImageConversion {
        loses_an_overshoot: loses_an_overshoot(accepts, produced, &target, &reading),
        target,
        also_accepted,
        alpha_removal: accepts.alpha_removal(),
        reading,
    }))
}

/// Whether what arrives in `produced` - `None` when known only at runtime,
/// never warned of - converted into `target`, loses an overshoot clamped by
/// the storage of a reader accepting `accepts` alone. `Radiance` shown
/// through a `reading` (a tonemap) is not clamped.
fn loses_an_overshoot(
    accepts: &Accepts,
    produced: Option<&Encoding>,
    target: &Encoding,
    reading: &BoundReading,
) -> bool {
    *reading == BoundReading::default()
        && produced.is_some_and(|produced| produced.is_clamped_into(target))
        && accepts.clamp_reason(&target.kind()) == Some(ClampReason::Storage)
}

/// The reading of an image its producer declares of `produced_kind`,
/// arriving in `produced` - `None` when known only at runtime - read as
/// `kind`: `Radiance` read as a `Color` is shown through the tonemap, as a
/// wire reads it by default; a `Color` never is. One declared `Radiance` and
/// known only at runtime may hold a `Color` (`Color < Radiance` plugs as it
/// is): the tonemap is then skipped (`TexelReading::new`).
fn radiance_shown_as(
    kind: &TypeKind,
    produced_kind: &TypeKind,
    produced: Option<&Encoding>,
) -> BoundReading {
    let shows_radiance = *kind == TypeKind::Color
        && produced.map_or(*produced_kind, Encoding::kind) == TypeKind::Radiance;
    match shows_radiance {
        true => BoundConversion::tonemap().reading,
        false => BoundReading::default(),
    }
}

/// What an image known only at runtime, declared of `produced_kind` and
/// arriving at an input named `name` reading `kind` as `accepts` says, is
/// converted to (`Accepts::best_target`), and the other encodings it passes
/// through as. One declared `Radiance` may hold a `Color` (`Color <
/// Radiance` plugs as it is), so it passes through as either colour kind
/// the input accepts, keeping its own (`target_of_its_kind`).
fn runtime_target(
    accepts: &Accepts,
    kind: TypeKind,
    produced_kind: &TypeKind,
    name: &str,
) -> Result<(Encoding, Vec<Encoding>)> {
    let Some(mut accepted) = accepts.listed(&kind) else {
        return Err(unsupported_error!(
            "an input whose encoding is another input's"
        ));
    };
    let other_color_kind = match (kind, produced_kind) {
        (TypeKind::Color, TypeKind::Radiance) => Some(TypeKind::Radiance),
        (TypeKind::Radiance, TypeKind::Radiance) => Some(TypeKind::Color),
        _ => None,
    };
    if let (Accepts::Color(_), Some(other)) = (accepts, other_color_kind) {
        for encoding in accepts.listed(&other).unwrap_or_default() {
            if !accepted.contains(&encoding) {
                accepted.push(encoding);
            }
        }
    }
    let best = Accepts::best_target(&accepted, None)
        .with_internal_context(|| format!("the input `{name}` accepts no {kind:?} encoding"))?;
    accepted.retain(|encoding| *encoding != best);
    Ok((best, accepted))
}

/// The kind an input accepting colours part by part reads one of `kind` as:
/// its own, unless it lists no encoding of it (`Radiance`, where only sRGB
/// is read) - then a `Color`, `Radiance` shown through the tonemap
/// (`image_conversion`).
// TODO(Color) a `radiance` part of its own in `ColorAccepts`, `None` for a
// reader of no `Radiance`, rather than a list that comes out empty.
fn read_kind(accepts: &Accepts, kind: TypeKind) -> TypeKind {
    match accepts.listed(&kind) {
        Some(listed) if listed.is_empty() => TypeKind::Color,
        Some(_) | None => kind,
    }
}

/// The warning `conversion` of what `from` makes, before the input
/// `input` of `reader`, deserves when it loses an overshoot
/// (`ImageConversion::loses_an_overshoot`). One whose effect needs [0, 1],
/// or a sink, asks the clamp: silent. `Radiance` is tonemapped, not clamped.
/// Attached to the UiNode that placed `reader`, if one did. See
/// `271-Color and Radiance.md`.
pub(crate) fn clamp_warning(
    graph: &IrGraph,
    reader: &IrNode,
    input: &str,
    from: OutputPinAddress,
    conversion: &ImageConversion,
) -> Option<Error> {
    if !conversion.loses_an_overshoot {
        return None;
    }
    let named =
        |label: Option<&str>| label.map_or("a node".to_owned(), |label| format!("'{label}'"));
    let producer = named(graph.nodes.get(from.node.0).and_then(DataNode::label));
    let warning = user_error!(
        "{} reads its '{input}' in 8 bits or as [0, 1]: what {producer} makes past 1 is clamped",
        named(reader.label()),
    )
    .fix(format!(
        "bring what {producer} makes into [0, 1] first, or read it where floats are kept"
    ));
    Some(match reader {
        IrNode::Call(call) => call.attach_to_placing_node(warning),
        _ => warning,
    })
}

impl PendingConversion {
    /// [`clamp_warning`], for the input `input` of `reader` it is pending
    /// before.
    pub(super) fn clamp_warning(
        &self,
        graph: &IrGraph,
        reader: &IrNode,
        input: &str,
    ) -> Option<Error> {
        clamp_warning(graph, reader, input, self.from, &self.conversion)
    }
}

/// The kind of the images `data_type` declares; `None` for anything else.
pub(super) fn declared_kind(data_type: &DataType) -> Option<TypeKind> {
    match data_type.as_slot()? {
        SlotType::Simple(simple) if simple.shape() == Shape::Image => Some(*simple.kind()),
        SlotType::Simple(_) | SlotType::Bundle { .. } => None,
    }
}
