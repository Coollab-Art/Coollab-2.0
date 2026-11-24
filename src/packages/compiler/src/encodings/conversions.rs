use super::produced::{ProducedEncodings, produced_encoding};
use crate::convert::target_showing;
use crate::data_graph::DataNode;
use crate::ir::{DtnConstant, DtnConvertImage, GraphOutput, IrGraph, IrNode, output_spec};
use crate::pin::{InputPinView, IntoOutputPin, OutputPin, OutputPinAddress, TypedAtConstruction};
use runtime::operations::prelude::{ClampedReading, DataType};
use slots::prelude::{ColorValue, ImageEncodingValue, RadianceValue};
use slots::{
    Accepts, AlphaRemoval, ClampReason, ColorLosses, Encoding, EncodingConversion, RadianceToColor,
    Shape, SimpleType, SlotType, TypeKind,
};
use utils::{Error, OptionExt, Result, internal_error, unsupported_error};

/// A conversion to insert before an input.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct PendingConversion {
    from: OutputPinAddress,
    conversion: ImageConversion,
    /// The reader its conversion warns of when it clamps an overshoot only
    /// the image's data says it holds
    /// (`ImageConversion::may_lose_an_overshoot_at_runtime`): such a
    /// conversion is its reader's own, never shared with another reader.
    warns_of_clamp: Option<ClampedReading>,
}

/// How an image input reads an image it does not accept as it is.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(crate) struct ImageConversion {
    /// The encoding it is converted to.
    pub(crate) target: Encoding,
    /// Passed through as they are: an image known only at runtime may already
    /// be in another encoding the input accepts.
    pub(crate) also_accepted: Vec<Encoding>,
    /// How it loses its alpha for a `target` without, and its `Radiance`
    /// for a `Color` target, as the input declares
    /// (`Accepts::alpha_removal`, `radiance_shown_as`).
    pub(crate) losses: ColorLosses,
    /// Whether a display colour past 1 is clamped into `target`, in [0, 1]
    /// only by its storage (`ClampReason::Storage`): what it held is lost,
    /// which `clamp_warning` warns of.
    pub(crate) loses_an_overshoot: bool,
    /// Whether what arrives, in an encoding known only at runtime, may be a
    /// `Color` past 1 clamped into `target` as `loses_an_overshoot` says:
    /// its conversion warns then, if it is (`OpConvertImage::warns_of_clamp`).
    pub(crate) may_lose_an_overshoot_at_runtime: bool,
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
    conversion.losses = pending.conversion.losses;
    conversion.warns_of_clamp = pending.warns_of_clamp.clone();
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
    let produced_kind = declared_kind(&output_spec(&graph.nodes, from)?.data_type);
    let conversion = match pin.data_type() {
        // An image of the kind it declares: no pin reads any image but one
        // being fed one.
        DataType::AnyImage { .. } => {
            let produced_kind = produced_kind.with_internal_context(|| {
                format!("`{}` reads an image, but is fed none", pin.name())
            })?;
            let produced = produced_encoding(graph, known, from)?;
            image_conversion(&produced_kind, accepts, pin.name(), produced.as_ref())?
        }
        DataType::Slot(SlotType::Simple(simple)) => {
            leaf_conversion(&simple, accepts, pin.name(), produced_kind, || {
                produced_encoding(graph, known, from)
            })?
        }
        DataType::Slot(SlotType::Bundle { .. }) | DataType::Plumbing { .. } => return Ok(None),
    };
    Ok(conversion.map(|conversion| PendingConversion {
        from,
        conversion,
        warns_of_clamp: None,
    }))
}

/// The conversion `output` needs to be what its caller reads
/// (`GraphOutput::accepts`), as an image input accepting that would.
pub(super) fn pending_conversion_of_output(
    graph: &IrGraph,
    known: &mut ProducedEncodings,
    output: &GraphOutput,
) -> Result<Option<PendingConversion>> {
    let Some(accepts) = &output.accepts else {
        return Ok(None);
    };
    let produced_kind = declared_kind(&output_spec(&graph.nodes, output.from)?.data_type)
        .with_internal_context(|| {
            format!("the output `{}` is read as an image, but is fed none", output.name)
        })?;
    let produced = produced_encoding(graph, known, output.from)?;
    let conversion = image_conversion(&produced_kind, accepts, &output.name, produced.as_ref())?;
    Ok(conversion.map(|conversion| PendingConversion {
        from: output.from,
        conversion,
        warns_of_clamp: None,
    }))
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
    let is_image = |pin: &dyn InputPinView| pin.data_type().is_image();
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
    let losses = ColorLosses {
        alpha: accepts.alpha_removal(),
        radiance: radiance_shown_as(accepts, &agreed.kind(), &produced_kind),
    };
    Ok(Some(PendingConversion {
        from,
        conversion: ImageConversion {
            target: agreed,
            also_accepted: Vec::new(),
            loses_an_overshoot: loses_an_overshoot(accepts, produced.as_ref(), &agreed, &losses),
            may_lose_an_overshoot_at_runtime: may_lose_an_overshoot_at_runtime(
                accepts,
                produced.as_ref(),
                &agreed,
                &losses,
            ),
            losses,
        },
        warns_of_clamp: None,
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
/// colour accepted part by part, `ColorAccepts::reads_as` the kind its
/// encoding holds when known, else the kind declared): an image of another
/// kind is our wiring bug, as is a colour encoded in the other colour kind
/// than it is declared. `Radiance` read where `Color` is is shown as the
/// input declares (`radiance_shown_as`).
pub(crate) fn image_conversion(
    produced_kind: &TypeKind,
    accepts: &Accepts,
    name: &str,
    produced: Option<&Encoding>,
) -> Result<Option<ImageConversion>> {
    if let Some(produced) = produced
        && produced_kind.is_color()
        && produced.kind().is_color()
        && produced.kind() != *produced_kind
    {
        return Err(internal_error!(
            "the image arriving at `{name}` is declared of {produced_kind:?}, but encoded {produced:?}"
        ));
    }
    let held_kind = produced.map_or(*produced_kind, Encoding::kind);
    let kind = match accepts {
        Accepts::List(listed) => listed.first().map_or(*produced_kind, Encoding::kind),
        Accepts::Color(colors) if held_kind.is_color() => colors.reads_as(held_kind),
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
    let radiance_to_color = radiance_shown_as(accepts, &kind, produced_kind);
    let (target, also_accepted) = if radiance_to_color.is_some() && produced.is_some() {
        let listed = accepts.listed(&kind).with_internal_context(|| {
            format!("the input `{name}` reads `Radiance` whose encoding is another input's")
        })?;
        // What `Radiance` is shown as is in [0, 1]: the first accepted holds
        // it.
        let shown = listed
            .first()
            .with_internal_context(|| format!("the input `{name}` accepts no {kind:?}"))?;
        (target_showing(*shown, radiance_to_color), Vec::new())
    } else {
        match accepts.conversion(&kind, produced) {
            EncodingConversion::Accepted => return Ok(None),
            EncodingConversion::To(target) => (target, Vec::new()),
            EncodingConversion::AtRuntime => runtime_target(accepts, kind, name)?,
        }
    };
    let losses = ColorLosses {
        alpha: accepts.alpha_removal(),
        radiance: radiance_to_color,
    };
    Ok(Some(ImageConversion {
        loses_an_overshoot: loses_an_overshoot(accepts, produced, &target, &losses),
        may_lose_an_overshoot_at_runtime: may_lose_an_overshoot_at_runtime(
            accepts, produced, &target, &losses,
        ),
        target,
        also_accepted,
        losses,
    }))
}

/// Whether what arrives in `produced` - `None` when known only at runtime,
/// decided then (`may_lose_an_overshoot_at_runtime`) - converted into
/// `target`, loses an overshoot clamped by the storage of a reader accepting
/// `accepts` alone. `Radiance` shown as a `Color` (`losses`) is not clamped
/// by accident.
fn loses_an_overshoot(
    accepts: &Accepts,
    produced: Option<&Encoding>,
    target: &Encoding,
    losses: &ColorLosses,
) -> bool {
    losses.radiance.is_none()
        && produced.is_some_and(|produced| produced.is_clamped_into(target))
        && accepts.clamp_reason(&target.kind()) == Some(ClampReason::Storage)
}

/// Whether what arrives in an encoding known only at runtime (`produced`
/// `None`) may lose an overshoot as [`loses_an_overshoot`] says, which only
/// its data tells.
fn may_lose_an_overshoot_at_runtime(
    accepts: &Accepts,
    produced: Option<&Encoding>,
    target: &Encoding,
    losses: &ColorLosses,
) -> bool {
    losses.radiance.is_none()
        && produced.is_none()
        && accepts.clamp_reason(&target.kind()) == Some(ClampReason::Storage)
}

/// How an image its producer declares of `produced_kind`, read as `kind` by
/// an input accepting `accepts`, shows `Radiance` as a `Color`: as the input
/// declares (`Accepts::radiance_to_color`), exactly where an image declared
/// `Radiance` is read as a `Color`; `None` elsewhere - a `Color` is never
/// tonemapped. Decided from the declared kinds alone, which every image
/// holds (`TexelSteps::between` errs on one that does not).
fn radiance_shown_as(
    accepts: &Accepts,
    kind: &TypeKind,
    produced_kind: &TypeKind,
) -> Option<RadianceToColor> {
    let shows_radiance = *kind == TypeKind::Color && *produced_kind == TypeKind::Radiance;
    shows_radiance.then(|| accepts.radiance_to_color())
}

/// What an image known only at runtime, arriving at an input named `name`
/// reading `kind` as `accepts` says, is converted to
/// (`Accepts::best_target`), and the other encodings it passes through as.
fn runtime_target(
    accepts: &Accepts,
    kind: TypeKind,
    name: &str,
) -> Result<(Encoding, Vec<Encoding>)> {
    let Some(mut accepted) = accepts.listed(&kind) else {
        return Err(unsupported_error!(
            "an input whose encoding is another input's"
        ));
    };
    let best = Accepts::best_target(&accepted, None)
        .with_internal_context(|| format!("the input `{name}` accepts no {kind:?} encoding"))?;
    accepted.retain(|encoding| *encoding != best);
    Ok((best, accepted))
}

/// The warning `conversion` of what `from` makes, before the input
/// `input` of `reader`, deserves when it loses an overshoot
/// (`ImageConversion::loses_an_overshoot`). A sink asks the clamp: silent.
/// `Radiance` is shown as a `Color` as its reader declares.
/// Attached to the UiNode that placed `reader`, if one did. See
/// `271-Color and Radiance.md`.
pub(crate) fn clamp_warning(
    graph: &IrGraph,
    reader: &IrNode,
    input: &str,
    from: OutputPinAddress,
    conversion: &ImageConversion,
) -> Option<Error> {
    conversion
        .loses_an_overshoot
        .then(|| clamped_reading(graph, reader, input, from).warning())
}

/// The reading by the input `input` of `reader` of what `from` makes, as a
/// clamp's warning names it.
fn clamped_reading(
    graph: &IrGraph,
    reader: &IrNode,
    input: &str,
    from: OutputPinAddress,
) -> ClampedReading {
    ClampedReading {
        reader: reader.label().map(ToOwned::to_owned),
        input: input.to_owned(),
        producer: (graph.nodes.get(from.node.0))
            .and_then(DataNode::label)
            .map(ToOwned::to_owned),
        placed_by: match reader {
            IrNode::Call(call) => call.call_site,
            _ => None,
        },
    }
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

    /// Before the input `input` of `reader`: its conversion warns of the
    /// clamp only the image's data can tell
    /// (`ImageConversion::may_lose_an_overshoot_at_runtime`), naming them.
    pub(super) fn read_by(mut self, graph: &IrGraph, reader: &IrNode, input: &str) -> Self {
        if self.conversion.may_lose_an_overshoot_at_runtime {
            self.warns_of_clamp = Some(clamped_reading(graph, reader, input, self.from));
        }
        self
    }
}

/// The kind of the images `data_type` declares; `None` for anything else.
pub(super) fn declared_kind(data_type: &DataType) -> Option<TypeKind> {
    match data_type.as_slot()? {
        SlotType::Simple(simple) if simple.shape() == Shape::Image => Some(*simple.kind()),
        SlotType::Simple(_) | SlotType::Bundle { .. } => None,
    }
}
