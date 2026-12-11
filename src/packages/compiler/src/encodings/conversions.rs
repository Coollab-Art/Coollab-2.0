use super::produced::{ProducedEncodings, produced_encoding};
use crate::convert::target_showing;
use crate::hir_graph::HirNode;
use crate::image::image_data_type_storing;
use crate::ir::{GraphOutput, HirConstant, HirConvertImage, IrGraph, IrNode, output_spec};
use crate::pin::{
    InputPinView, IntoOutputPin, OutputPin, OutputPinAddress, PinType, TypedAtConstruction,
};
use runtime::operations::prelude::{ClampedReading, DataType};
use slots::prelude::ImageStorageValue;
use slots::{
    AcceptedAsItIs, AcceptedEncodings, AlphaRemoval, ClampReason, ColorLosses, ColorSpace,
    Encoding, Form, GridShape, Held, InputAdaptation, LeafType, RadianceToColor, SlotType,
    StorageFormats, Stored, ValueType,
};
use utils::{Error, OptionExt, Result, ResultExt, internal_error, unsupported_error};

/// A conversion to insert before an input.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct PendingConversion {
    from: OutputPinAddress,
    conversion: ImageConversion,
    /// The reader its conversion warns of when it clamps an overshoot only
    /// the image's data says it holds (`OvershootLoss::OnlyItsDataTells`):
    /// such a conversion is its reader's own, never shared with another
    /// reader.
    runtime_clamp_warning: Option<ClampedReading>,
}

/// How an image input reads an image it does not accept as it is.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(crate) struct ImageConversion {
    /// The encoding it is converted to, and the format it is stored in.
    pub(crate) target: Stored,
    /// Passed through as it is: an image known only at runtime may already be
    /// as the input accepts.
    pub(crate) also_accepted: Option<AcceptedAsItIs>,
    /// How it loses its alpha for a `target` without, and its `Radiance`
    /// for a `Color` target, as the input declares
    /// (`AcceptedEncodings::alpha_removal`, `radiance_shown_as`).
    pub(crate) losses: ColorLosses,
    pub(crate) overshoot_loss: OvershootLoss,
}

/// Whether a conversion clamps a `Color` past 1 into a `target` in [0, 1]
/// only by its storage (`ClampReason::Storage`), losing what it held.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum OvershootLoss {
    None,
    /// What arrives overshoots: `clamp_warning` warns of it.
    Certain,
    /// What arrives is in an encoding known only at runtime: its conversion
    /// warns if it overshoots (`OpConvertImage::runtime_clamp_warning`).
    OnlyItsDataTells,
}

pub(super) fn add_conversion(
    graph: &mut IrGraph,
    pending: &PendingConversion,
) -> Result<OutputPin<TypedAtConstruction>> {
    let image = OutputPin::new_typed(
        pending.from,
        output_spec(&graph.nodes, pending.from)?.pin_type,
    );
    let target = graph.add_atomic(HirConstant::new(ImageStorageValue(
        pending.conversion.target,
    )));
    let mut conversion = HirConvertImage::new();
    conversion.image.connect_dyn(image)?;
    conversion.target.connect(target);
    conversion.also_accepted = pending.conversion.also_accepted.clone();
    conversion.losses = pending.conversion.losses;
    conversion.runtime_clamp_warning = pending.runtime_clamp_warning.clone();
    // What it reads is of its target's ValueType, which the others its reader
    // accepts are too.
    conversion.output_type = image_data_type_storing(&pending.conversion.target.encoding());
    Ok(graph.add_atomic(conversion).into_output_pin())
}

/// The conversion `pin` needs (`leaf_conversion`).
pub(super) fn pending_conversion_of(
    graph: &IrGraph,
    known: &mut ProducedEncodings,
    pin: &dyn InputPinView,
) -> Result<Option<PendingConversion>> {
    // A Bundle's parts are rebuilt into leaf pins first
    // (`rebundle_per_member`).
    let (Some(accepts), Some(from)) = (pin.root_accepts(), pin.from()) else {
        return Ok(None);
    };
    let formats = pin.root_formats();
    if *accepts == AcceptedEncodings::Any && formats.is_none() {
        return Ok(None);
    }
    // A ValueFunction pin accepts nothing, so it returned above: its values convert in its
    // consumer's code, never on a wire.
    let conversion = match pin.pin_type().into_data_type()? {
        // An image of the ValueType it declares: no pin reads any image but one
        // being fed one.
        DataType::AnyImage { .. } => {
            return pending_image_conversion(graph, known, from, accepts, formats, pin.name());
        }
        DataType::Slot(SlotType::Leaf(leaf)) => {
            let produced_value_type =
                declared_value_type(&output_spec(&graph.nodes, from)?.pin_type);
            leaf_conversion(
                &leaf,
                accepts,
                formats,
                pin.name(),
                produced_value_type,
                || produced_encoding(graph, known, from),
            )?
        }
        DataType::Slot(SlotType::Bundle { .. }) | DataType::Plumbing { .. } => return Ok(None),
    };
    Ok(conversion.map(|conversion| PendingConversion::new(from, conversion)))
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
    pending_image_conversion(graph, known, output.from, accepts, None, &output.name)
}

/// The conversion the image `from` makes needs, read through `accepts` and
/// `formats` by the input or output `name`.
fn pending_image_conversion(
    graph: &IrGraph,
    known: &mut ProducedEncodings,
    from: OutputPinAddress,
    accepts: &AcceptedEncodings,
    formats: Option<&StorageFormats>,
    name: &str,
) -> Result<Option<PendingConversion>> {
    let produced_value_type = declared_value_type(&output_spec(&graph.nodes, from)?.pin_type)
        .with_internal_context(|| format!("`{name}` reads an image, but is fed none"))?;
    let produced = produced_image(graph, known, from, name)?;
    let conversion = image_conversion(
        &produced_value_type,
        accepts,
        formats,
        name,
        produced.as_ref(),
    )?;
    Ok(conversion.map(|conversion| PendingConversion::new(from, conversion)))
}

/// What the image `from` makes is stored as, when the compiler knows it, read
/// by `name`: an internal error for an image described as a single value.
pub(crate) fn produced_image(
    graph: &IrGraph,
    known: &mut ProducedEncodings,
    from: OutputPinAddress,
    name: &str,
) -> Result<Option<Stored>> {
    stored_image(produced_encoding(graph, known, from)?, name)
}

/// `produced`, of an image arriving at `name`, as it is stored: an internal error for an image
/// described as a single value.
fn stored_image(produced: Option<Held>, name: &str) -> Result<Option<Stored>> {
    produced
        .map(|held| {
            held.stored().with_internal_context(|| {
                format!("the image arriving at `{name}` is described as a single value, {held:?}")
            })
        })
        .transpose()
}

/// The conversion `pin`, which shares its encoding with `leader`
/// (`LeafInput::same_encoding_as`), needs: to what `leader` receives once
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
        |pin: &dyn InputPinView| pin.pin_type().as_data().is_some_and(DataType::is_image);
    if !is_image(pin) || !is_image(leader) {
        return pending_conversion_of(graph, known, pin);
    }
    let (Some(from), Some(leader_from)) = (pin.from(), leader.from()) else {
        return Ok(None);
    };
    let agreed = match pending_conversion_of(graph, known, leader)? {
        Some(PendingConversion { conversion, .. }) if conversion.also_accepted.is_none() => {
            Some(conversion.target)
        }
        Some(_) => None,
        None => produced_image(graph, known, leader_from, leader.name())?,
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
    let conversion = accepts.adaptation(
        &agreed.value_type(),
        Some(&Held::Stored(agreed)),
        pin.root_formats(),
    )?;
    if conversion != InputAdaptation::None {
        return Err(internal_error!(
            "`{}` shares the encoding of `{}`, {agreed:?}, which it does not accept",
            pin.name(),
            leader.name()
        ));
    }
    let produced = produced_image(graph, known, from, pin.name())?;
    if produced.is_some_and(|produced| produced.holds_as(&agreed)) {
        return Ok(None);
    }
    let produced_value_type = declared_value_type(&output_spec(&graph.nodes, from)?.pin_type)
        .unwrap_or(agreed.value_type());
    let losses = ColorLosses {
        alpha: accepts.alpha_removal(),
        radiance: radiance_shown_as(accepts, &agreed.value_type(), &produced_value_type),
    };
    Ok(Some(PendingConversion::new(
        from,
        ImageConversion {
            target: agreed,
            also_accepted: None,
            overshoot_loss: overshoot_loss(accepts, produced.as_ref(), &agreed, &losses),
            losses,
        },
    )))
}

/// The conversion an input of `leaf` accepting `accepts` and requiring
/// one of `formats`, named `name`, needs when it reads an image in an encoding or a
/// format it does not accept (`image_conversion`), what feeds it declaring
/// images of `produced_value_type` (`None`: of the input's own) held as
/// `produced`. A colour value carries no encoding at runtime, so one asked in
/// another space, or premultiplied, is refused; one asked without alpha is
/// composited over black where a uniform is written, the only way a value
/// loses its alpha.
pub(super) fn leaf_conversion(
    leaf: &LeafType,
    accepts: &AcceptedEncodings,
    formats: Option<&StorageFormats>,
    name: &str,
    produced_value_type: Option<ValueType>,
    produced: impl FnOnce() -> Result<Option<Held>>,
) -> Result<Option<ImageConversion>> {
    let value_type = leaf.value_type();
    match leaf.form() {
        // Stored in a texture: an image, a row of texels.
        form if GridShape::of_function(form).is_some() => {
            let produced = stored_image(produced()?, name)?;
            return image_conversion(
                &produced_value_type.unwrap_or(*value_type),
                accepts,
                formats,
                name,
                produced.as_ref(),
            );
        }
        // No IrNode converts a buffer: one in an encoding or a format the
        // input does not accept is refused, unless only its data tells, which
        // its reader then checks.
        Form::List => {
            let produced = produced()?;
            return match accepts.adaptation(value_type, produced.as_ref(), formats)? {
                InputAdaptation::Convert(target) => Err(unsupported_error!(
                    "converting a buffer of {produced:?} to one of {target:?}, which the input `{name}` reads"
                )),
                InputAdaptation::Bake(target) => Err(unsupported_error!(
                    "storing a buffer of {produced:?} as {target:?}, which the input `{name}` reads"
                )),
                InputAdaptation::None | InputAdaptation::AtRuntime => Ok(None),
            };
        }
        form if form.is_function_of_a_position_3d() => {}
        Form::Value => {}
        Form::Function { .. } => {
            return Err(unsupported_error!(
                "converting a {}, a function other than of one position, which the input `{name}` reads",
                SlotType::Leaf(leaf.clone())
            ));
        }
    }
    if !value_type.is_color() {
        return Ok(None);
    }
    let held = Encoding::of_cpu_value(*value_type)
        .with_internal_context(|| format!("no value holds a {value_type:?}"))?;
    match accepts.adaptation(value_type, Some(&Held::Value(held)), formats)? {
        // A value narrows - into [0, 1], into nits - and its alpha is
        // composited over black, at a uniform's write, nowhere else.
        InputAdaptation::Convert(target)
            if held.color_space().map(ColorSpace::id)
                != target.encoding().color_space().map(ColorSpace::id)
                || (held.alpha() != target.encoding().alpha() && target.encoding().has_alpha()) =>
        {
            Err(unsupported_error!(
                "converting a colour value from {held:?} to {target:?}"
            ))
        }
        // TODO(Color) a value without alpha of its own, or a wire policy
        // (an `OpConvert` whose alpha step is `AlphaRemoval::Drop`), would
        // carry the drop to the uniform's write.
        InputAdaptation::Convert(_) if accepts.alpha_removal() == AlphaRemoval::Drop => Err(
            unsupported_error!("dropping the alpha of a colour value at the input `{name}`"),
        ),
        InputAdaptation::None | InputAdaptation::Convert(_) => Ok(None),
        InputAdaptation::Bake(target) => Err(internal_error!(
            "the input `{name}` reads a colour value stored as {target:?}: a single value has no format"
        )),
        // Accepted in the space another input names, known only at runtime: its code converts
        // what arrives (`slots::CodeEncoding::ColorSpaceAtRuntime`).
        InputAdaptation::AtRuntime if accepts.reads_color_in_a_space_at_runtime() => Ok(None),
        InputAdaptation::AtRuntime => Err(unsupported_error!(
            "converting a colour value at the input `{name}`, whose encoding is known only at runtime"
        )),
    }
}

/// The conversion an image input named `name` accepting `accepts` and
/// requiring one of `formats` needs when what arrives - an image its producer
/// declares of `produced_value_type`, stored as `produced`, `None` when known
/// only at runtime - is not accepted; `None` when it is. The input reads
/// images of its accepted encodings' ValueType (for a colour accepted part by
/// part, `ColorAccepts::reads_as` the ValueType its encoding holds when
/// known, else the ValueType declared): an image of another ValueType is our
/// wiring bug, as is a colour encoded in the other colour ValueType than it
/// is declared. `Radiance` read where `Color` is is shown as the input
/// declares (`radiance_shown_as`). These are the losses where no wire chose,
/// realized by `OpConvertImage`, cheaper than code and a bake; a wire's
/// conversion is code (`compiler::convert`, `351-One Conversion Plan.md`).
pub(crate) fn image_conversion(
    produced_value_type: &ValueType,
    accepts: &AcceptedEncodings,
    formats: Option<&StorageFormats>,
    name: &str,
    produced: Option<&Stored>,
) -> Result<Option<ImageConversion>> {
    if let Some(produced) = produced
        && produced_value_type.is_color()
        && produced.value_type().is_color()
        && produced.value_type() != *produced_value_type
    {
        return Err(internal_error!(
            "the image arriving at `{name}` is declared of {produced_value_type:?}, but encoded {produced:?}"
        ));
    }
    let held_value_type = produced.map_or(*produced_value_type, Stored::value_type);
    let value_type = match accepts {
        AcceptedEncodings::Any => held_value_type,
        AcceptedEncodings::List(listed) => listed
            .first()
            .map_or(*produced_value_type, Encoding::value_type),
        AcceptedEncodings::Color(colors) if held_value_type.is_color() => {
            colors.reads_as(held_value_type)
        }
        AcceptedEncodings::Color(_) => ValueType::Color,
    };
    // Known when compiling even where the encoding is not: an image's ValueType
    // is its declared type's.
    if held_value_type != value_type && !(held_value_type.is_color() && value_type.is_color()) {
        return Err(internal_error!(
            "the input `{name}` reads images of {value_type:?}, but receives one of {held_value_type:?}"
        ));
    }
    let radiance_to_color = radiance_shown_as(accepts, &value_type, produced_value_type);
    let (target, also_accepted) = if radiance_to_color.is_some() && produced.is_some() {
        let listed = accepts.listed(&value_type).with_internal_context(|| {
            format!("the input `{name}` reads `Radiance` whose encoding is another input's")
        })?;
        // What `Radiance` is shown as is in [0, 1]: the first accepted holds
        // it.
        let shown = listed
            .first()
            .with_internal_context(|| format!("the input `{name}` accepts no {value_type:?}"))?;
        let shown = target_showing(*shown, radiance_to_color);
        (Stored::conversion_target(shown, produced, formats)?, None)
    } else {
        let incoming = produced.map(|produced| Held::Stored(*produced));
        match accepts.adaptation(&value_type, incoming.as_ref(), formats)? {
            InputAdaptation::None => return Ok(None),
            InputAdaptation::Convert(Held::Stored(target)) => (target, None),
            InputAdaptation::Convert(Held::Value(target)) => {
                return Err(internal_error!(
                    "the image arriving at `{name}` converted to {target:?}, a single value's encoding"
                ));
            }
            InputAdaptation::Bake(baked) => {
                let produced = produced.with_internal_context(|| {
                    format!("the image arriving at `{name}` baked though known only at runtime")
                })?;
                let baked = Stored::new(produced.encoding(), baked)
                    .internal_context("baking an image into the format its reader requires")?;
                (baked, None)
            }
            // Accepted in the space another input names, known only at runtime: its code samples
            // the image and converts it (`slots::CodeEncoding::ColorSpaceAtRuntime`).
            InputAdaptation::AtRuntime if accepts.listed(&value_type).is_none() => return Ok(None),
            InputAdaptation::AtRuntime => runtime_target(accepts, formats, value_type, name)?,
        }
    };
    let losses = ColorLosses {
        alpha: accepts.alpha_removal(),
        radiance: radiance_to_color,
    };
    Ok(Some(ImageConversion {
        overshoot_loss: overshoot_loss(accepts, produced, &target, &losses),
        target,
        also_accepted,
        losses,
    }))
}

/// Whether what arrives stored as `produced` (`None`: known only at
/// runtime), converted into `target` with `losses`, loses an overshoot to the
/// storage of a reader accepting `accepts` alone.
fn overshoot_loss(
    accepts: &AcceptedEncodings,
    produced: Option<&Stored>,
    target: &Stored,
    losses: &ColorLosses,
) -> OvershootLoss {
    if accepts.clamp_reason(&target.value_type()) != Some(ClampReason::Storage) {
        return OvershootLoss::None;
    }
    match produced {
        Some(produced) if losses.clamps_an_overshoot(&produced.encoding(), &target.encoding()) => {
            OvershootLoss::Certain
        }
        // `Radiance` shown as a `Color` is tonemapped, never clamped.
        None if losses.radiance.is_none() => OvershootLoss::OnlyItsDataTells,
        Some(_) | None => OvershootLoss::None,
    }
}

/// How an image its producer declares of `produced_value_type`, read as `value_type` by
/// an input accepting `accepts`, shows `Radiance` as a `Color`: as the input
/// declares (`AcceptedEncodings::radiance_to_color`), exactly where an image declared
/// `Radiance` is read as a `Color`; `None` elsewhere - a `Color` is never
/// tonemapped. Decided from the declared ValueTypes alone, which every image
/// holds (`TexelSteps::between` errs on one that does not).
fn radiance_shown_as(
    accepts: &AcceptedEncodings,
    value_type: &ValueType,
    produced_value_type: &ValueType,
) -> Option<RadianceToColor> {
    let shows_radiance =
        *value_type == ValueType::Color && *produced_value_type == ValueType::Radiance;
    shows_radiance.then(|| accepts.radiance_to_color())
}

/// What an image known only at runtime, arriving at an input named `name`
/// reading `value_type` as `accepts` and `formats` say, is converted to
/// (`AcceptedEncodings::best_target`, stored as `Stored::conversion_target`
/// gives), and what it passes through as.
fn runtime_target(
    accepts: &AcceptedEncodings,
    formats: Option<&StorageFormats>,
    value_type: ValueType,
    name: &str,
) -> Result<(Stored, Option<AcceptedAsItIs>)> {
    let accepted = accepts.listed(&value_type).with_internal_context(|| {
        format!("the input `{name}` accepts its encoding at runtime, but lists none")
    })?;
    let best = AcceptedEncodings::best_target(&accepted, None).with_internal_context(|| {
        format!("the input `{name}` accepts no {value_type:?} encoding")
    })?;
    let best = Stored::conversion_target(best, None, formats)?;
    let as_it_is = AcceptedAsItIs {
        encodings: accepted.into_owned(),
        formats: formats.cloned(),
    };
    Ok((best, Some(as_it_is)))
}

/// The warning `conversion` of what `from` makes, before the input
/// `input` of `reader`, deserves when it loses an overshoot
/// (`OvershootLoss::Certain`). A sink asks the clamp: silent. `Radiance` is
/// shown as a `Color` as its reader declares. Attached to the UiNode that
/// placed `reader`, if one did. See `271-Color and Radiance.md`.
pub(crate) fn clamp_warning(
    graph: &IrGraph,
    reader: &IrNode,
    input: &str,
    from: OutputPinAddress,
    conversion: &ImageConversion,
) -> Option<Error> {
    (conversion.overshoot_loss == OvershootLoss::Certain)
        .then(|| clamped_reading(graph, reader, input, from).warning())
}

/// The reading by the input `input` of `reader` of what `from` makes, as a
/// clamp's warning names it.
pub(crate) fn clamped_reading(
    graph: &IrGraph,
    reader: &IrNode,
    input: &str,
    from: OutputPinAddress,
) -> ClampedReading {
    ClampedReading {
        reader: reader.label().map(ToOwned::to_owned),
        input: input.to_owned(),
        producer: (graph.nodes.get(from.node.0))
            .and_then(HirNode::label)
            .map(ToOwned::to_owned),
        placed_by: reader.placed_by(),
    }
}

impl PendingConversion {
    fn new(from: OutputPinAddress, conversion: ImageConversion) -> Self {
        Self {
            from,
            conversion,
            runtime_clamp_warning: None,
        }
    }

    /// It, pending before the input `input` of `reader`, its conversion
    /// warning at runtime of a clamp only the image's data tells
    /// (`OvershootLoss::OnlyItsDataTells`), and the warning of a clamp known
    /// now ([`clamp_warning`]).
    pub(super) fn read_by(
        mut self,
        graph: &IrGraph,
        reader: &IrNode,
        input: &str,
    ) -> (Self, Option<Error>) {
        if self.conversion.overshoot_loss == OvershootLoss::OnlyItsDataTells {
            self.runtime_clamp_warning = Some(clamped_reading(graph, reader, input, self.from));
        }
        let warning = clamp_warning(graph, reader, input, self.from, &self.conversion);
        (self, warning)
    }
}

/// The ValueType of the images - or the rows of texels - `pin_type` declares; `None` for anything
/// else.
pub(super) fn declared_value_type(pin_type: &PinType) -> Option<ValueType> {
    let data = pin_type.as_data().filter(|data| data.is_texture())?;
    let leaf = data.as_slot()?.as_leaf()?;
    Some(*leaf.value_type())
}
