use crate::conversion::WireValueTypes;
use crate::{
    AlphaRemoval, Application, Blocked, Bridge, Carrier, ConvertedInto, Dimension, Domain, Feeding,
    FitTarget, Form, InputKind, InputSlotContract, LeafType, Offer, OptionId, OutputSlotContract,
    PlainType, RadianceToColor, ReadIn, ReadPoint, ResolutionOffer, ResolutionSource, Route,
    SlotId, SlotType, StorageRequirement, ValueType, ValueTypeStep, bridge_routing,
    fits_the_domain_of, lifted_type, parameters_besides_the_point, refused_wire_into_value_only,
};
use serde::{Deserialize, Serialize};
use utils::{Error, user_error};

/// What plugging one slot into another takes in the user graph: the one
/// predicate the editor, the compiler and an importer all ask. The compiled
/// graph spells out every conversion its offer resolves as an explicit one.
#[derive(Clone, PartialEq, Debug)]
pub enum Plug {
    /// Through a conversion, each part at its default unless the wire
    /// chooses another; nothing when the types are the same.
    Allowed(Offer),
    /// Through the scenes of `bridge`, which no conversion replaces, placed on the wire: `offer`
    /// what the output of its last takes into the input.
    Bridged {
        bridge: Bridge,
        offer: Offer,
    },
    Refused(Refusal),
}

/// Why a wire does not plug.
#[derive(Clone, PartialEq, Debug)]
pub enum Refusal {
    /// The input takes no wire, whatever it carries
    /// ([`InputSlotContract::takes_a_wire`]).
    NoWire,
    /// No conversion bridges the types: the operations that could, possibly
    /// none.
    Types(Vec<QuickFix>),
    /// A single value computed by code ([`Carrier::Code`]: a Brick computing a single value)
    /// into an input of data, read on the CPU (a Table's row count), where only a readback
    /// would get it.
    SingleValueOfCode,
    /// A function into an input of code reading it at no point ([`ReadPoint::NoPoint`]), which
    /// it would be lifted into elsewhere: into one taking a single value, or a function of a point
    /// into one taking a function of no point ([`Form::lifts_into_function`]). The operations
    /// that could take one, possibly none.
    ReadAtNoPoint(Vec<QuickFix>),
    /// A function of a point into an input of code taking a function of no point, which would
    /// read it at its reader's point but for these parameters, none of them the point.
    // TODO(Functions) bind them to the input's own parameters as a scene passed as a function has
    // its arguments chosen (`Signature::inputs_matching_parameters_in`, through
    // `Interface::arguments_for`): a graph scene passed as a function of several arguments could
    // produce such a function.
    ParametersBesidesThePoint(Vec<ValueType>),
    /// The scene `scene_label` wired where a function is read, which it cannot be passed as
    /// (`Interface::read_as_function_by`).
    NotPassedAs {
        scene_label: String,
        blocked: Blocked,
    },
}

impl Refusal {
    /// What could be inserted to bridge it.
    pub fn fixes(&self) -> &[QuickFix] {
        match self {
            Refusal::NoWire
            | Refusal::SingleValueOfCode
            | Refusal::ParametersBesidesThePoint(_)
            | Refusal::NotPassedAs { .. } => &[],
            Refusal::Types(fixes) | Refusal::ReadAtNoPoint(fixes) => fixes,
        }
    }
}

/// What the error of a refused wire carries when unplugging the wire into one input of its
/// source would let it plug: the input of a scene passed as a function, which takes its argument
/// there. Found with `Error::find`, for an app to offer removing that wire.
#[derive(Clone, PartialEq, Debug)]
pub struct UnplugSourceInput(pub SlotId);

/// A UiNode inserted to bridge what no conversion can: an operation with
/// inputs of its own, not a reading of the value.
#[derive(
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Debug,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
    strum::IntoStaticStr,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum QuickFix {
    SampleImage,
    AverageColor,
    /// An Optional only plugs into something that handles its absence.
    HandleAbsence,
}

/// The end a wire comes from: a slot's type, the domain it declares if
/// any, and its options if an Enum.
#[derive(Clone, Copy, Debug)]
pub struct PlugEnd<'a> {
    pub slot_type: &'a SlotType,
    pub domain: Option<&'a Domain>,
    pub options: &'a [OptionId],
    /// What its values travel as: what an output gives, what an input takes.
    pub carrier: Carrier,
}

/// The end a wire goes into: what it declares of the values it takes, how
/// it loses alpha (`AcceptedEncodings::alpha_removal`) and shows `Radiance` as a
/// `Color` (`AcceptedEncodings::radiance_to_color`), the defaults of a wire into it,
/// whether a wire may feed it at all, and where a function wired into it is baked at.
#[derive(Clone, Copy, Debug)]
pub struct PlugTo<'a> {
    pub end: PlugEnd<'a>,
    pub alpha_removal: AlphaRemoval,
    pub radiance_to_color: RadianceToColor,
    pub feeding: Feeding,
    /// A role input's code reads a function by the domain rule ([`Application::ByDomainRule`]).
    pub input_kind: InputKind,
    /// What it does with the alpha of a colour lifted into it.
    pub lifted_alpha: LiftedAlpha,
    /// Where an input of code reads what is wired into it: a function is lifted only at its
    /// point.
    pub read_point: ReadPoint,
    /// What it requires where it reads stored data.
    pub storage: Option<&'a StorageRequirement>,
    /// The inputs of an image's size of the scene it belongs to
    /// (`Interface::image_size_inputs`), which a function baked for it may take its resolution
    /// from.
    pub size_inputs: &'a [SlotId],
}

/// What an input of code does with the alpha of a colour lifted into it, which its placement
/// decides (`BoundTypes::lifted_alpha`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LiftedAlpha {
    /// Its reader removes it, as it declares ([`PlugTo::alpha_removal`]).
    Removed,
    /// It is the subject whose alpha its scene's colours carry on
    /// ([`Interface::forwards_alpha_through`](crate::Interface::forwards_alpha_through)): its
    /// code reads the colour straight, its alpha kept.
    Forwarded,
}

impl<'a> PlugEnd<'a> {
    /// No domain, no option, carrying data.
    pub fn new(slot_type: &'a SlotType) -> Self {
        Self {
            slot_type,
            domain: None,
            options: &[],
            carrier: Carrier::Data,
        }
    }

    /// An output of `slot_type` (its type where it is placed), with what
    /// `contract` declares of its values when known.
    pub fn of_output(slot_type: &'a SlotType, contract: Option<&'a OutputSlotContract>) -> Self {
        let Some(leaf) = contract.and_then(OutputSlotContract::leaf) else {
            return Self::new(slot_type);
        };
        Self {
            slot_type,
            domain: leaf.domain.as_ref(),
            options: &leaf.options,
            carrier: leaf.carrier(),
        }
    }
}

impl<'a> PlugTo<'a> {
    /// No domain, no option, compositing alpha over black, tonemapping
    /// `Radiance`.
    pub fn new(slot_type: &'a SlotType) -> Self {
        Self {
            end: PlugEnd::new(slot_type),
            alpha_removal: AlphaRemoval::default(),
            radiance_to_color: RadianceToColor::default(),
            feeding: Feeding::WireOrValue,
            input_kind: InputKind::Ordinary,
            lifted_alpha: LiftedAlpha::Removed,
            read_point: ReadPoint::ItsPoint,
            storage: None,
            size_inputs: &[],
        }
    }

    /// An input of `slot_type` (its type where it is placed), with what
    /// `contract` declares of its values when known - its leaf in `dimension`, the one its scene
    /// is placed in -, of a scene whose inputs of an image's size are `size_inputs`, doing with
    /// the alpha of a colour lifted into it as `lifted_alpha` says.
    pub fn of_input(
        slot_type: &'a SlotType,
        contract: Option<&'a InputSlotContract>,
        dimension: Dimension,
        size_inputs: &'a [SlotId],
        lifted_alpha: LiftedAlpha,
    ) -> Self {
        let feeding = match contract {
            // Its value is baked into the code: a wire's is known only as it runs.
            Some(contract) if contract.compile_time => Feeding::ValueOnly,
            Some(contract) => contract.feeding,
            None => Feeding::WireOrValue,
        };
        let Some(leaf) = contract.and_then(|contract| contract.leaf_in(dimension)) else {
            return Self {
                feeding,
                size_inputs,
                lifted_alpha,
                ..Self::new(slot_type)
            };
        };
        Self {
            end: PlugEnd {
                slot_type,
                domain: leaf.domain.as_ref(),
                options: &leaf.options,
                carrier: leaf.carrier(),
            },
            alpha_removal: leaf.encodings.alpha_removal(),
            radiance_to_color: leaf.encodings.radiance_to_color(),
            feeding,
            input_kind: contract.map_or(InputKind::Ordinary, InputSlotContract::input_kind),
            lifted_alpha,
            read_point: leaf.read_point,
            storage: leaf.storage.as_ref(),
            size_inputs,
        }
    }
}

impl QuickFix {
    /// For a user: what it would insert.
    pub fn label(self) -> &'static str {
        match self {
            QuickFix::SampleImage => "a Sample Image node",
            QuickFix::AverageColor => "an Average Colour node",
            QuickFix::HandleAbsence => "a node handling its absence",
        }
    }

    /// How it is written in a command's arguments.
    pub fn id(self) -> &'static str {
        self.into()
    }
}

/// What plugging `from` into `to` takes: through a [`Bridge`] only where nothing else plugs it,
/// or where it would lift a function of something other than a point - a function of a number
/// into a shape, making its reader a function of that number, a meaning nobody wires one there
/// for.
pub fn plug(from: PlugEnd<'_>, to: PlugTo<'_>) -> Plug {
    let direct = plug_directly(from, to);
    let bridgeable = match &direct {
        Err(_) => true,
        Ok(offer) => {
            offer.application() == Application::Lifted
                && (from.slot_type.as_leaf())
                    .is_some_and(|leaf| !leaf.form().is_function_of_a_point())
        }
    };
    if bridgeable && let Some((bridge, offer)) = bridge_routing(from, to, plug_directly) {
        return Plug::Bridged { bridge, offer };
    }
    match direct {
        Ok(offer) => Plug::Allowed(offer),
        Err(refusal) => Plug::Refused(refusal),
    }
}

/// [`plug`], through no bridge.
pub(crate) fn plug_directly(from: PlugEnd<'_>, to: PlugTo<'_>) -> Result<Offer, Refusal> {
    let offer = plug_values(from, to)?;
    Ok(match resolution_offer(from, to) {
        Some(resolution) => offer.baked_at(resolution),
        None => offer,
    })
}

/// Where a function from `from` may be baked at for `to`, an input of stored data whose own
/// resolution falls back, the producer's own size, which a function has none of; `None` for
/// anything else.
fn resolution_offer(from: PlugEnd<'_>, to: PlugTo<'_>) -> Option<ResolutionOffer> {
    let storage = to.storage?;
    let falls_back = match storage.resolution {
        ResolutionSource::Native => true,
        ResolutionSource::FromInput(_)
        | ResolutionSource::RenderSize
        | ResolutionSource::HostFootprint => false,
    };
    (falls_back && from.carrier == Carrier::Code && to.end.carrier == Carrier::Data).then(|| {
        ResolutionOffer {
            default: storage.resolution.clone(),
            size_inputs: to.size_inputs.to_vec(),
        }
    })
}

/// What plugging `from` into `to` takes of the values it carries.
fn plug_values(from: PlugEnd<'_>, to: PlugTo<'_>) -> Result<Offer, Refusal> {
    if !to.feeding.takes_a_wire() {
        return Err(Refusal::NoWire);
    }
    let (SlotType::Leaf(from_type), SlotType::Leaf(to_type)) = (from.slot_type, to.end.slot_type)
    else {
        return connect_as_is(from.slot_type, to.end.slot_type);
    };
    // Into a function stored as data - an image - it is a constant function, baked filling it.
    if (from.carrier, to.end.carrier) == (Carrier::Code, Carrier::Data)
        && *from_type.form() == Form::Value
        && *to_type.form() == Form::Value
    {
        return Err(Refusal::SingleValueOfCode);
    }
    // An Enum only plugs into one that has every option it can send.
    if *from_type.value_type() == ValueType::Enum
        && *to_type.value_type() == ValueType::Enum
        && from
            .options
            .iter()
            .any(|option| !to.end.options.contains(option))
    {
        return Err(Refusal::Types(vec![]));
    }
    if to.end.carrier == Carrier::Code
        && to.read_point == ReadPoint::ItsPoint
        && let Some(applied) = plug_lifted_or_by_domain(from_type, to_type, from, to)
    {
        return applied;
    }
    if *from_type.form() != Form::Value && *to_type.form() == Form::Value {
        let fixes = sampling_fixes(from_type);
        return Err(match to.read_point {
            ReadPoint::ItsPoint => Refusal::Types(fixes),
            ReadPoint::NoPoint => Refusal::ReadAtNoPoint(fixes),
        });
    }
    // Into a function its code calls, a function it does not fit as it is is read at its
    // reader's point, or not at all.
    if to.end.carrier == Carrier::Code {
        if to.read_point == ReadPoint::NoPoint
            && from_type.form().lifts_into_function(to_type.form())
        {
            return Err(Refusal::ReadAtNoPoint(sampling_fixes(from_type)));
        }
        let besides_the_point = parameters_besides_the_point(to_type, from_type);
        if !besides_the_point.is_empty() {
            return Err(Refusal::ParametersBesidesThePoint(besides_the_point));
        }
    }
    // TODO(Slots) a column whose values need a conversion, value by value.
    if ConvertedInto::of(to_type.form()).is_none() {
        return connect_as_is(from.slot_type, to.end.slot_type);
    }
    let Some((kind, alpha_removal)) = type_conversion(from_type, to_type, &to) else {
        return Err(Refusal::Types(vec![]));
    };
    if from_type.wrappers().optional && !to_type.wrappers().optional {
        return Err(Refusal::Types(vec![QuickFix::HandleAbsence]));
    }
    let fit_into = if kind == Some(ValueTypeStep::Drawn) {
        // Drawn into its coverage, an opacity, already in [0, 1]: no fit to offer, which the
        // shader drawing it would not apply.
        let coverage = LeafType::of(ValueType::Opacity, from_type.form().clone());
        if fit_into(&coverage, to_type, None, to.end.domain).is_some() {
            // TODO(Slots) a coverage fitted into a domain leaving out part of [0, 1], once the
            // shader drawing it applies a fit.
            return Err(Refusal::Types(vec![]));
        }
        None
    } else {
        fit_into(from_type, to_type, from.domain, to.end.domain)
    };
    Ok(Offer::new(
        kind,
        alpha_removal,
        fit_into,
        WireValueTypes {
            from: *from_type.value_type(),
            to: *to_type.value_type(),
        },
    ))
}

/// What could be inserted to read one value of `from_type`, a function: a sample of it, or the
/// average colour of an ImageFunction.
fn sampling_fixes(from_type: &LeafType) -> Vec<QuickFix> {
    match (
        from_type.is_function_of_a_position_2d(),
        from_type.value_type(),
    ) {
        (true, ValueType::Color | ValueType::Radiance) => {
            vec![QuickFix::SampleImage, QuickFix::AverageColor]
        }
        (true, _) => vec![QuickFix::SampleImage],
        (false, _) => vec![],
    }
}

/// What a wire from a function takes into `to`, an input of code reading a single value of
/// `to_type` ([`crate::Application`]): the function lifted, read at its reader's point, or else,
/// into a role input, called at its value by the domain rule; `None` where neither applies. A
/// subject forwarding alpha ([`LiftedAlpha::Forwarded`]) takes the alpha of a single value lifted
/// into it, which its code reads straight: none is removed.
fn plug_lifted_or_by_domain(
    from_type: &LeafType,
    to_type: &LeafType,
    from: PlugEnd<'_>,
    to: PlugTo<'_>,
) -> Option<Result<Offer, Refusal>> {
    let lifted = lifted_type(to_type, from_type)?;
    let forwarded = to.lifted_alpha == LiftedAlpha::Forwarded
        && *to_type.form() == Form::Value
        && from_type.wrappers().with_alpha
        && !to_type.wrappers().with_alpha;
    let lifted = SlotType::Leaf(lifted.with_alpha_if(forwarded));
    let into_lifted = PlugTo {
        end: PlugEnd {
            slot_type: &lifted,
            ..to.end
        },
        ..to
    };
    if let Ok(offer) = plug_values(from, into_lifted) {
        return Some(Ok(offer.applied_as(Application::Lifted)));
    }
    (to.input_kind == InputKind::Role && fits_the_domain_of(to_type, from_type))
        .then(|| Ok(Offer::NOTHING.applied_as(Application::ByDomainRule)))
}

/// The user error of a wire from `from` into `to`, an input the user knows
/// as `input`, which `plug` refuses as `refusal` says: what to insert between
/// them, if anything.
pub fn refusal_error(from: &SlotType, to: &SlotType, input: &str, refusal: &Refusal) -> Error {
    let fixes = match refusal {
        Refusal::NoWire => return refused_wire_into_value_only(input),
        Refusal::SingleValueOfCode => {
            return user_error!(
                "a {from} computed by code does not plug into '{input}', which takes a {to} stored as data"
            )
            .fix(format!(
                "wire it into an input whose code calls it (a Brick's, an ISF's), or set the value of '{input}' in the Inspector"
            ));
        }
        Refusal::NotPassedAs {
            scene_label,
            blocked,
        } => {
            return blocked.error().context(format!(
                "'{scene_label}' does not plug into '{input}', which takes a {to}"
            ));
        }
        Refusal::ParametersBesidesThePoint(parameters) => {
            let types = (parameters.iter())
                .map(|parameter| parameter.label())
                .collect::<Vec<_>>()
                .join(" and ");
            return user_error!(
                "the {from} wired into '{input}' takes {types} arguments, which nothing passes: '{input}' reads a function wired into it only at the point its node is evaluated at"
            )
            .fix(format!(
                "wire into '{input}' a function of the point alone, such as an image, or a {to}"
            ));
        }
        Refusal::ReadAtNoPoint(fixes) => {
            let refused = user_error!(
                "'{input}' is read by a vertex shader, which runs once per corner, not per pixel: a {from} cannot drive it"
            );
            let wire_a_value = format!("wire a single value into '{input}', such as a Sine");
            return refused.fix(match insertion(fixes) {
                Some(insertion) => format!("{wire_a_value}, or {insertion}"),
                None => wire_a_value,
            });
        }
        Refusal::Types(fixes) => fixes,
    };
    let refused = user_error!("a {from} does not plug into '{input}', which takes a {to}");
    refused.fix(insertion(fixes).unwrap_or_else(|| {
        format!("remove the wire into '{input}', or plug in an output of the type it expects")
    }))
}

/// The fix inserting one of `fixes` between the two ends of a wire; `None` for none.
fn insertion(fixes: &[QuickFix]) -> Option<String> {
    let labels: Vec<&str> = fixes.iter().map(|fix| fix.label()).collect();
    (!labels.is_empty()).then(|| format!("insert {} between them", labels.join(" or ")))
}

/// What connects only as it is (`SlotType::connects_as_is`): a Bundle, a column, a
/// volume, whose conversion would take one per member or per value.
// TODO(Slots) a wire into a Bundle whose members need a conversion, member
// by member.
fn connect_as_is(from: &SlotType, to: &SlotType) -> Result<Offer, Refusal> {
    if from.connects_as_is(to) {
        Ok(Offer::NOTHING)
    } else if from.clone().optional() == to.clone().optional() {
        Err(Refusal::Types(vec![QuickFix::HandleAbsence]))
    } else {
        Err(Refusal::Types(vec![]))
    }
}

/// What a value of `from_type` from a source declaring `from_domain` is fitted into, in an
/// input of `to_type` declaring `to_domain`: the one place a range is enforced, whatever the
/// ValueTypes. Its domain, declared or its ValueType's (an `Index` never negative), where the
/// source may leave it - a hard limit, even on a percentage; else the range of the percentage or
/// the opacity it takes ([`ValueType::fraction_range`]), a soft one, from a value that is neither
/// and may leave it. A percentage of a range has no range to be fitted into, unbounded.
fn fit_into(
    from_type: &LeafType,
    to_type: &LeafType,
    from_domain: Option<&Domain>,
    to_domain: Option<&Domain>,
) -> Option<FitTarget> {
    let source = source_range(from_type, from_domain);
    let domain = to_domain
        .copied()
        .or_else(|| Domain::of_value_type(to_type.value_type()))
        .filter(|target| !target.contains(&source));
    if let Some(domain) = domain {
        return Some(FitTarget::Domain(domain));
    }
    (to_type.value_type().fraction_range())
        .filter(|_| from_type.value_type().fraction_range().is_none())
        .filter(|range| {
            (range.as_domain()).is_ok_and(|fraction_domain| !fraction_domain.contains(&source))
        })
        .map(FitTarget::FractionRange)
}

/// The values a source can send: the domain it declares, or its ValueType's. A
/// ValueType with no domain sends anything once read as a number (`Radiance`'s
/// lightness, a `Color`'s past 1).
fn source_range(slot_type: &LeafType, declared: Option<&Domain>) -> Domain {
    declared
        .copied()
        .or_else(|| Domain::of_value_type(slot_type.value_type()))
        .unwrap_or(Domain::UNBOUNDED)
}

/// The ValueType step and the alpha step between the two types alone, wrappers
/// aside from optional, as `reader` loses alpha where it composites and
/// shows `Radiance` as a `Color`; `None` when there is no sensible
/// conversion.
fn type_conversion(
    from: &LeafType,
    to: &LeafType,
    reader: &PlugTo<'_>,
) -> Option<(Option<ValueTypeStep>, Option<AlphaRemoval>)> {
    if from == to {
        return Some((None, None));
    }
    if from.is_subtype_of(to) {
        return Some((Some(ValueTypeStep::Subtype), None));
    }
    if (from.wrappers().maybe_infinite && !to.wrappers().maybe_infinite)
        || !from.form().fits_into(to.form())
    {
        return None;
    }
    let kind = if from.value_type() == to.value_type() {
        None
    } else {
        Some(
            match ValueTypeStep::between(from.value_type(), from.form(), to.value_type())? {
                ValueTypeStep::Route(
                    route @ Route {
                        read_in: ReadIn::ShownAsColor(_),
                        ..
                    },
                ) => ValueTypeStep::Route(Route {
                    read_in: ReadIn::ShownAsColor(reader.radiance_to_color),
                    ..route
                }),
                step => step,
            },
        )
    };
    let alpha = alpha_step(from, to, kind.as_ref(), reader.alpha_removal);
    Some((kind, alpha))
}

/// A colour with alpha into a slot without loses it as the reader declares, one of a ValueType
/// compositing over black means nothing to (a direction read of a colour) always dropping it.
fn alpha_step(
    from: &LeafType,
    to: &LeafType,
    step: Option<&ValueTypeStep>,
    alpha_removal: AlphaRemoval,
) -> Option<AlphaRemoval> {
    // Read as four plain numbers but a colour, the alpha is the fourth.
    let keeps_the_alpha_as_a_number = (step.and_then(ValueTypeStep::route))
        .is_some_and(|route| route.through == PlainType::Vector4 && !to.value_type().is_color());
    if !from.wrappers().with_alpha || to.wrappers().with_alpha || keeps_the_alpha_as_a_number {
        return None;
    }
    let is_composited = matches!(
        to.value_type(),
        ValueType::Color | ValueType::Radiance | ValueType::Number | ValueType::Percentage
    );
    Some(if is_composited {
        alpha_removal
    } else {
        AlphaRemoval::Drop
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        AcceptedEncodings, Affine, AngleUnit, ColorSpaceId, ColorToNumber, Conversion, Encoding,
        Fit, FrequencyUnit, Parameters, PercentageToNumber, RadianceToColor, ReadOut, Rounding,
        SubtypeReading, TimeUnit, TruthThreshold, ValueRange,
    };

    fn single(value_type: ValueType) -> SlotType {
        SlotType::single(value_type)
    }

    fn plugged(from: ValueType, to: ValueType) -> Plug {
        plug(PlugEnd::new(&single(from)), PlugTo::new(&single(to)))
    }

    /// A Value's value takes no wire, even of its own type.
    #[test]
    fn nothing_plugs_into_an_input_no_wire_feeds() {
        let number = single(ValueType::Number);
        let contract = InputSlotContract::new(
            SlotId::new("value").unwrap(),
            LeafType::single(ValueType::Number),
            AcceptedEncodings::only(Encoding::Number),
        )
        .value_only();
        let plugged = plug(
            PlugEnd::new(&number),
            PlugTo::of_input(
                &number,
                Some(&contract),
                Dimension::Two,
                &[],
                LiftedAlpha::Removed,
            ),
        );
        assert_eq!(plugged, Plug::Refused(Refusal::NoWire));
    }

    /// Nor does a compile-time input.
    #[test]
    fn nothing_plugs_into_a_compile_time_input() {
        let number = single(ValueType::Number);
        let mut contract = InputSlotContract::new(
            SlotId::new("value").unwrap(),
            LeafType::single(ValueType::Number),
            AcceptedEncodings::only(Encoding::Number),
        );
        contract.compile_time = true;
        let plugged = plug(
            PlugEnd::new(&number),
            PlugTo::of_input(
                &number,
                Some(&contract),
                Dimension::Two,
                &[],
                LiftedAlpha::Removed,
            ),
        );
        assert_eq!(plugged, Plug::Refused(Refusal::NoWire));
    }

    fn allowed(plug: Plug) -> Offer {
        match plug {
            Plug::Allowed(offer) => offer,
            Plug::Bridged { bridge, .. } => panic!("bridged through {bridge:?}"),
            Plug::Refused(refusal) => panic!("refused: {refusal:?}"),
        }
    }

    fn kind_of(plug: Plug) -> Option<ValueTypeStep> {
        allowed(plug).value_type_step()
    }

    /// The route a plug offers, at its defaults.
    fn route_of(plug: Plug) -> Route {
        allowed(plug).route().expect("a route")
    }

    /// The two halves of the route between single values of `from` and `to`.
    fn halves(from: ValueType, to: ValueType) -> (ReadOut, ReadIn) {
        let route = route_of(plugged(from, to));
        (route.read_out, route.read_in)
    }

    fn fit_of(plug: Plug) -> Option<FitTarget> {
        allowed(plug).fit_into().copied()
    }

    /// A fit into a `Percentage`'s range.
    fn into_percentage_range() -> Option<FitTarget> {
        ValueType::Percentage
            .percentage_range()
            .map(FitTarget::FractionRange)
    }

    #[test]
    fn the_same_type_plugs_with_no_conversion() {
        let offer = allowed(plugged(ValueType::Number, ValueType::Number));
        assert!(!offer.has_choice());
        assert!(
            offer
                .resolved(&offer.default_choice())
                .unwrap()
                .converts_nothing()
        );
    }

    #[test]
    fn a_subtype_plugs_without_asking() {
        for (from, to) in [
            (ValueType::Integer, ValueType::Number),
            (ValueType::Percentage, ValueType::Color),
            (ValueType::Number, ValueType::Radiance),
            (ValueType::Color, ValueType::Radiance),
        ] {
            let offer = allowed(plugged(from, to));
            assert_eq!(offer.value_type_step(), Some(ValueTypeStep::Subtype));
        }
    }

    /// Two enums of one ValueType are told apart by their options: a text
    /// alignment does not plug into a resize placement.
    #[test]
    fn an_enum_plugs_only_into_one_with_all_its_options() {
        let option = |id: &str| OptionId::new(id).unwrap();
        let mode = single(ValueType::Enum);
        let fast = [option("fast")];
        let fast_or_slow = [option("fast"), option("slow")];
        let left = [option("left")];
        let plugged = |from: &[OptionId], to: &[OptionId]| {
            plug(
                PlugEnd {
                    options: from,
                    ..PlugEnd::new(&mode)
                },
                PlugTo {
                    end: PlugEnd {
                        options: to,
                        ..PlugEnd::new(&mode)
                    },
                    ..PlugTo::new(&mode)
                },
            )
        };
        assert_eq!(
            plugged(&fast, &fast_or_slow),
            Plug::Allowed(allowed(plugged(&fast, &fast)))
        );
        assert_eq!(
            plugged(&fast_or_slow, &fast),
            Plug::Refused(Refusal::Types(vec![]))
        );
        assert_eq!(plugged(&left, &fast), Plug::Refused(Refusal::Types(vec![])));
    }

    /// The default reading of each plug that has several.
    #[test]
    fn a_plug_with_several_readings_asks_with_a_default() {
        assert_eq!(
            halves(ValueType::Percentage, ValueType::Number),
            (ReadOut::OfRange(PercentageToNumber::AsIs), ReadIn::AsIs),
            "until connecting copies the input's range onto the wire"
        );
        let as_percentage = plugged(ValueType::Number, ValueType::Percentage);
        assert!(route_of(as_percentage.clone()).keeps_the_numbers());
        assert_eq!(fit_of(as_percentage), into_percentage_range());
        assert_eq!(
            halves(ValueType::Number, ValueType::Integer),
            (ReadOut::AsIs, ReadIn::Rounded(Rounding::Round))
        );
        assert_eq!(
            halves(ValueType::Radiance, ValueType::Color),
            (
                ReadOut::AsIs,
                ReadIn::ShownAsColor(RadianceToColor::Tonemap)
            )
        );
        let lightness = plugged(ValueType::Color, ValueType::Percentage);
        assert_eq!(
            route_of(lightness.clone()).read_out,
            ReadOut::ColorAsNumber(ColorToNumber::Lightness)
        );
        assert_eq!(
            fit_of(lightness),
            into_percentage_range(),
            "a Color can overshoot"
        );
        assert_eq!(
            fit_of(plugged(ValueType::Radiance, ValueType::Percentage)),
            into_percentage_range(),
            "Radiance's lightness can exceed 1"
        );
        let integer = plugged(ValueType::Integer, ValueType::Percentage);
        assert!(route_of(integer.clone()).keeps_the_numbers());
        assert_eq!(fit_of(integer), into_percentage_range());
        assert_eq!(
            halves(ValueType::Color, ValueType::Vector3),
            (ReadOut::Channels(ColorSpaceId::Srgb), ReadIn::AsIs),
            "a colour's channels, in a space the wire picks"
        );
        assert_eq!(
            halves(ValueType::Vector4, ValueType::Radiance),
            (ReadOut::AsIs, ReadIn::Channels(ColorSpaceId::LinearSrgb))
        );
    }

    /// An opacity is read as a colour - white at that alpha - and as a number without asking; a
    /// number is read as one, offered the fits into [0, 1] as a percentage is, and a percentage
    /// as it is, 50% half there.
    #[test]
    fn an_opacity_converts_without_a_reading() {
        for (to, reading) in [
            (ValueType::Color, SubtypeReading::WhiteAtAlpha),
            (ValueType::Radiance, SubtypeReading::WhiteAtAlpha),
            (ValueType::Number, SubtypeReading::Kept),
        ] {
            let offer = allowed(plugged(ValueType::Opacity, to));
            assert_eq!(
                offer.value_type_step(),
                Some(ValueTypeStep::Subtype),
                "{to:?}"
            );
            assert_eq!(
                ValueType::Opacity.subtype_reading(to),
                Some(reading),
                "into {to:?}, never through a number's grey"
            );
        }
        let from_number = plugged(ValueType::Number, ValueType::Opacity);
        assert!(route_of(from_number.clone()).keeps_the_numbers());
        assert_eq!(
            fit_of(from_number),
            Some(FitTarget::FractionRange(ValueRange::new(0.0, 1.0)))
        );
        let from_percentage = allowed(plugged(ValueType::Percentage, ValueType::Opacity));
        assert_eq!(
            from_percentage.route().map(|route| route.read_out),
            Some(ReadOut::OfRange(PercentageToNumber::AsIs))
        );
        assert_eq!(from_percentage.fit_into(), None);
    }

    /// A function's values are converted value by value, as a single value's are: a curve of a
    /// number into a function of the age computing an opacity reads each number as one, its
    /// percentage argument passed as the number it reads as is.
    #[test]
    fn a_function_plugs_into_a_function_of_another_value_type_converted() {
        let function_of = |parameter, value_type| {
            let parameters = vec![parameter];
            SlotType::Leaf(LeafType::of(
                value_type,
                Form::Function {
                    parameters: Parameters::new(parameters).unwrap(),
                },
            ))
        };
        let curve = function_of(ValueType::Number, ValueType::Number);
        let fade = function_of(ValueType::Percentage, ValueType::Opacity);
        let offer = allowed(plug(PlugEnd::new(&curve), PlugTo::new(&fade)));
        assert!(offer.route().is_some_and(|route| route.keeps_the_numbers()));
        assert!(
            !offer
                .resolved(&offer.default_choice())
                .unwrap()
                .converts_nothing()
        );
        let same_values = function_of(ValueType::Percentage, ValueType::Number);
        allowed(plug(PlugEnd::new(&curve), PlugTo::new(&same_values)));
        assert_eq!(
            plug(
                PlugEnd::new(&function_of(ValueType::Number, ValueType::Text)),
                PlugTo::new(&fade)
            ),
            Plug::Refused(Refusal::Types(vec![]))
        );
    }

    #[test]
    fn times_frequencies_angles_and_sizes_are_read_in_a_unit() {
        assert_eq!(
            halves(ValueType::Duration, ValueType::Number),
            (ReadOut::InTimeUnit(TimeUnit::Seconds), ReadIn::AsIs)
        );
        assert_eq!(
            halves(ValueType::Number, ValueType::Duration),
            (ReadOut::AsIs, ReadIn::InTimeUnit(TimeUnit::Seconds))
        );
        assert_eq!(
            halves(ValueType::TimePoint, ValueType::Number),
            (ReadOut::InTimeUnit(TimeUnit::Seconds), ReadIn::AsIs)
        );
        assert_eq!(
            halves(ValueType::Frequency, ValueType::Number),
            (ReadOut::InFrequencyUnit(FrequencyUnit::Hertz), ReadIn::AsIs)
        );
        for number in [ValueType::Number, ValueType::Integer, ValueType::Opacity] {
            assert_eq!(
                halves(number, ValueType::Angle),
                (ReadOut::AsIs, ReadIn::InAngleUnit(AngleUnit::Turns)),
                "{number:?}"
            );
        }
        assert_eq!(
            halves(ValueType::TimePoint, ValueType::Angle),
            (
                ReadOut::InTimeUnit(TimeUnit::Seconds),
                ReadIn::InAngleUnit(AngleUnit::Turns)
            ),
            "a turn a second"
        );
        assert_eq!(
            halves(ValueType::Size2D, ValueType::ImageSize),
            (ReadOut::AsIs, ReadIn::Rounded(Rounding::Round))
        );
        assert_eq!(
            kind_of(plugged(ValueType::ImageSize, ValueType::Size2D)),
            Some(ValueTypeStep::Subtype)
        );
    }

    #[test]
    fn a_bool_and_a_number_are_read_as_each_other() {
        for into in [ValueType::Number, ValueType::Color, ValueType::Radiance] {
            assert_eq!(
                kind_of(plugged(ValueType::Bool, into)),
                Some(ValueTypeStep::Subtype),
                "into {into:?}: black or white once a colour"
            );
        }
        assert!(route_of(plugged(ValueType::Bool, ValueType::Percentage)).keeps_the_numbers());
        for from in [ValueType::Number, ValueType::Integer, ValueType::Percentage] {
            assert_eq!(
                route_of(plugged(from, ValueType::Bool)).read_in,
                ReadIn::AboveThreshold(TruthThreshold::DEFAULT),
                "from {from:?}"
            );
        }
        assert_eq!(
            route_of(plugged(ValueType::SignedPercentage, ValueType::Bool)).read_in,
            ReadIn::AboveThreshold(TruthThreshold::SIGNED),
            "true when positive"
        );
    }

    /// A number plugs into a length, a negative one kept (a length may be negative), the same
    /// numbers, with no choice to offer, and a length back into a number; a vector into a
    /// position, and a vector into a direction normalized.
    #[test]
    fn the_same_numbers_plug_both_ways() {
        let offer = allowed(plugged(ValueType::Number, ValueType::Length));
        assert!(offer.route().is_some_and(|route| route.keeps_the_numbers()));
        assert!(!offer.has_choice());
        let applied = offer.resolved(&offer.default_choice()).unwrap();
        assert!(applied.value.fit.is_none());
        assert!(!applied.converts_nothing());
        let image =
            |value_type| SlotType::Leaf(LeafType::of(value_type, Form::FUNCTION_OF_A_POSITION_2D));
        let into_image = allowed(plug(
            PlugEnd::new(&image(ValueType::Number)),
            PlugTo::new(&image(ValueType::Length)),
        ));
        assert!(
            !into_image
                .resolved(&into_image.default_choice())
                .unwrap()
                .converts_nothing()
        );
        assert!(route_of(plugged(ValueType::Length, ValueType::Number)).keeps_the_numbers());
        assert!(route_of(plugged(ValueType::Vector2, ValueType::Position2D)).keeps_the_numbers());
        assert_eq!(
            halves(ValueType::Displacement3D, ValueType::Direction3D),
            (ReadOut::AsIs, ReadIn::Normalized)
        );
    }

    /// The remap `choice` reads its percentage by, from `from`'s range.
    fn resolved_remap(offer: &Offer, choice: &Conversion) -> Affine {
        let step = offer.resolved(choice).unwrap().value.value_type_step;
        let route = step.and_then(|step| step.route()).expect("a route");
        let from = offer.source_value_type().unwrap();
        route.read_out.remap_of(from).unwrap().expect("a remap")
    }

    /// A percentage of a range into a number is read as is until connecting the wire copies the
    /// range the input shows onto it, when it has both ends: remapped onto that range from then
    /// on, whatever the input shows later. A `SignedPercentage` too, from [-1, 1].
    #[test]
    fn a_percentage_into_a_number_is_remapped_onto_the_range_copied_when_plugged() {
        let offer = allowed(plugged(ValueType::Percentage, ValueType::Number));
        let default = offer.default_choice();
        assert_eq!(
            offer.chosen_route(&default).map(|route| route.read_out),
            Some(ReadOut::OfRange(PercentageToNumber::AsIs))
        );
        let two_to_ten = ValueRange::new(2., 10.);
        let plugged_choice = offer.choice_on_plugging(two_to_ten).unwrap();
        assert_eq!(
            plugged_choice.read_out,
            Some(ReadOut::OfRange(PercentageToNumber::Remap(two_to_ten)))
        );
        assert!(offer.admits(&plugged_choice));
        assert_eq!(resolved_remap(&offer, &plugged_choice).applied(0.5), 6.);
        let signed = allowed(plugged(ValueType::SignedPercentage, ValueType::Number));
        let onto_zero_to_ten = signed.choice_on_plugging(ValueRange::new(0., 10.)).unwrap();
        let remap = resolved_remap(&signed, &onto_zero_to_ten);
        assert_eq!((remap.applied(-1.), remap.applied(1.)), (0., 10.));
        assert_eq!(
            allowed(plugged(ValueType::Number, ValueType::Integer)).choice_on_plugging(two_to_ten),
            None,
            "nothing to copy onto a wire reading no percentage"
        );
    }

    /// A percentage of a range is unbounded: 1.2, 120% of the range, reaches an input of its own
    /// type unclamped.
    #[test]
    fn a_percentage_reaches_an_input_of_its_type_unclamped() {
        for percentage in [ValueType::Percentage, ValueType::SignedPercentage] {
            assert!(allowed(plugged(percentage, percentage)).converts_nothing());
        }
    }

    /// A number into a percentage of a range is kept as is by default, its clamp, wrap and
    /// remap into the percentage's range offered.
    #[test]
    fn a_number_into_a_percentage_is_kept_as_is_by_default() {
        for to in [ValueType::Percentage, ValueType::SignedPercentage] {
            let offer = allowed(plugged(ValueType::Number, to));
            assert!(offer.route().is_some_and(|route| route.keeps_the_numbers()));
            let default = offer.default_choice();
            assert_eq!(default.fit, Some(Fit::AsIs), "into {to:?}");
            assert_eq!(offer.resolved(&default).unwrap().value.fit, None);
            for fit in [Fit::Clamp, Fit::Wrap, Fit::Remap(ValueRange::new(0., 5.))] {
                let chosen = Conversion {
                    fit: Some(fit),
                    ..default.clone()
                };
                assert!(offer.admits(&chosen), "{fit:?} into {to:?}");
            }
        }
        let offer = allowed(plugged(ValueType::Number, ValueType::Percentage));
        let clamp = Conversion {
            fit: Some(Fit::Clamp),
            ..offer.default_choice()
        };
        let clamped = offer.resolved(&clamp).unwrap().value.fit.unwrap();
        assert_eq!((clamped.fitted(1.2), clamped.fitted(-0.2)), (1., 0.));
    }

    /// One percentage of a range into the other is remapped between their ranges by default, as
    /// is offered.
    #[test]
    fn a_percentage_into_the_other_is_remapped_between_their_ranges() {
        let remapped = |from, to| {
            let offer = allowed(plugged(from, to));
            let default = offer.default_choice();
            let as_is = Conversion {
                read_out: Some(ReadOut::OfRange(PercentageToNumber::AsIs)),
                ..default.clone()
            };
            assert!(offer.admits(&as_is));
            assert_eq!(
                (offer.resolved(&as_is).unwrap().value.value_type_step)
                    .and_then(|step| step.route())
                    .map(|route| route.keeps_the_numbers()),
                Some(false),
                "a percentage read as is is still a reading of it"
            );
            resolved_remap(&offer, &default)
        };
        let into_percentage = remapped(ValueType::SignedPercentage, ValueType::Percentage);
        assert_eq!(
            [-1., 0., 1.].map(|value| into_percentage.applied(value)),
            [0., 0.5, 1.]
        );
        let into_signed = remapped(ValueType::Percentage, ValueType::SignedPercentage);
        assert_eq!(
            [0., 0.5, 1.].map(|value| into_signed.applied(value)),
            [-1., 0., 1.]
        );
    }

    /// An input declaring its own domain - a rate never negative - still fits what may leave
    /// it into it, clamped by default, never as is: a value outside would be useless. One
    /// percentage into the other is still remapped first.
    #[test]
    fn a_declared_domain_still_clamps_by_default() {
        let into_non_negative = |from, to| {
            let (from, to) = (single(from), single(to));
            allowed(plug(
                PlugEnd::new(&from),
                PlugTo {
                    end: PlugEnd {
                        domain: Some(&Domain::NON_NEGATIVE),
                        ..PlugEnd::new(&to)
                    },
                    ..PlugTo::new(&to)
                },
            ))
        };
        for (from, to) in [
            (ValueType::Number, ValueType::Number),
            (ValueType::Number, ValueType::Percentage),
            (ValueType::Percentage, ValueType::Percentage),
            (ValueType::SignedPercentage, ValueType::Percentage),
        ] {
            let default = into_non_negative(from, to).default_choice();
            assert_eq!(default.fit, Some(Fit::Clamp), "{from:?} into {to:?}");
        }
        let offer = into_non_negative(ValueType::SignedPercentage, ValueType::Percentage);
        assert_eq!(
            resolved_remap(&offer, &offer.default_choice()).applied(-1.),
            0.
        );
        assert!((offer.resolved(&offer.default_choice()).unwrap().value.fit).is_some());
    }

    /// A shape into an ImageFunction input, or a function of what an opacity reads as, is drawn
    /// into its coverage, offering no choice: a coverage needs no fit. A single distance, which no
    /// pixel spreads, is not drawn: it reads as its distance.
    #[test]
    fn a_shape_plugs_drawn_into_what_an_opacity_reads_as() {
        let shape = SlotType::Leaf(LeafType::of(
            ValueType::SignedDistance,
            Form::FUNCTION_OF_A_POSITION_2D,
        ));
        let image = SlotType::function_of_a_position_2d(ValueType::Color);
        for value_type in [
            ValueType::Color,
            ValueType::Radiance,
            ValueType::Number,
            ValueType::Opacity,
            ValueType::Percentage,
            ValueType::SignedPercentage,
            ValueType::Length,
        ] {
            let into = SlotType::function_of_a_position_2d(value_type);
            let offer = allowed(plug(PlugEnd::new(&shape), PlugTo::new(&into)));
            assert_eq!(
                offer.value_type_step(),
                Some(ValueTypeStep::Drawn),
                "into {value_type:?}"
            );
            assert!(!offer.has_choice(), "into {value_type:?}");
        }
        assert_ne!(
            allowed(plug(
                PlugEnd::new(&single(ValueType::SignedDistance)),
                PlugTo::new(&image)
            ))
            .value_type_step(),
            Some(ValueTypeStep::Drawn)
        );
        for into in [ValueType::Color, ValueType::Number, ValueType::Integer] {
            assert!(
                route_of(plugged(ValueType::SignedDistance, into)).read_out == ReadOut::AsIs,
                "a single distance into {into:?}"
            );
        }
    }

    /// A single colour computed by code (a Brick computing a single value) plugs into an input of
    /// code, which calls it, and into an image, baked filling it, not into a single value of data,
    /// where no shader computes it; a function of a position does, baked into an image.
    #[test]
    fn a_single_value_of_code_plugs_only_into_code() {
        let color = single(ValueType::Color);
        let of = |slot_type, carrier| PlugEnd {
            carrier,
            ..PlugEnd::new(slot_type)
        };
        let into = |slot_type, carrier| PlugTo {
            end: of(slot_type, carrier),
            ..PlugTo::new(slot_type)
        };
        assert_eq!(
            plug(of(&color, Carrier::Code), into(&color, Carrier::Data)),
            Plug::Refused(Refusal::SingleValueOfCode)
        );
        allowed(plug(of(&color, Carrier::Code), into(&color, Carrier::Code)));
        allowed(plug(of(&color, Carrier::Data), into(&color, Carrier::Code)));
        let image = SlotType::function_of_a_position_2d(ValueType::Color);
        allowed(plug(of(&image, Carrier::Code), into(&image, Carrier::Data)));
        allowed(plug(of(&color, Carrier::Code), into(&image, Carrier::Data)));
    }

    /// A function into stored data at its producer's own size, which a function has none of, may
    /// be baked at the render size or the size another input receives; an image, which has one,
    /// and an input whose resolution never falls back offer no choice.
    #[test]
    fn a_resolution_is_offered_only_where_it_falls_back_for_a_function() {
        use crate::{SampleType, StorageFormats};
        let image = SlotType::function_of_a_position_2d(ValueType::Color);
        let size = SlotId::new("size").unwrap();
        let sizes = [size.clone()];
        let resolution_offered = |carrier, resolution| {
            let storage = StorageRequirement::new(
                StorageFormats::Sampled(SampleType::Float { filterable: true }),
                resolution,
            );
            let to = PlugTo {
                storage: Some(&storage),
                size_inputs: &sizes,
                ..PlugTo::new(&image)
            };
            let from = PlugEnd {
                carrier,
                ..PlugEnd::new(&image)
            };
            allowed(plug(from, to))
        };
        let offer = resolution_offered(Carrier::Code, ResolutionSource::Native);
        let resolution = offer
            .resolution()
            .expect("a function into a native resolution");
        assert_eq!(
            resolution.choices(),
            vec![
                None,
                Some(ResolutionSource::RenderSize),
                Some(ResolutionSource::FromInput(size.clone()))
            ]
        );
        let from_a_removed_input = Conversion {
            resolution: Some(ResolutionSource::FromInput(SlotId::new("gone").unwrap())),
            ..offer.default_choice()
        };
        assert!(offer.applied(Some(&from_a_removed_input)).fell_back());
        let offered = |carrier, resolution| {
            resolution_offered(carrier, resolution)
                .resolution()
                .is_some()
        };
        assert!(!offered(Carrier::Data, ResolutionSource::Native));
        assert!(!offered(Carrier::Code, ResolutionSource::FromInput(size)));
    }

    #[test]
    fn unrelated_kinds_are_refused() {
        assert_eq!(
            plugged(ValueType::Text, ValueType::Number),
            Plug::Refused(Refusal::Types(vec![]))
        );
    }

    #[test]
    fn an_image_into_a_single_value_offers_an_operation_instead() {
        let image = SlotType::function_of_a_position_2d(ValueType::Color);
        let refused = plug(PlugEnd::new(&image), PlugTo::new(&single(ValueType::Color)));
        assert_eq!(
            refused,
            Plug::Refused(Refusal::Types(vec![
                QuickFix::SampleImage,
                QuickFix::AverageColor
            ]))
        );
    }

    /// Removing alpha composites over black, unless the reader declares it
    /// drops it, as a glTF OPAQUE material does.
    #[test]
    fn removing_alpha_follows_the_reader_compositing_by_default() {
        let with_alpha = SlotType::Leaf(LeafType::single(ValueType::Color).with_alpha());
        let color = single(ValueType::Color);
        let alpha_of =
            |reader: PlugTo<'_>| allowed(plug(PlugEnd::new(&with_alpha), reader)).alpha_removal();
        assert_eq!(
            alpha_of(PlugTo::new(&color)),
            Some(AlphaRemoval::CompositeOverBlack)
        );
        assert_eq!(
            alpha_of(PlugTo {
                alpha_removal: AlphaRemoval::Drop,
                ..PlugTo::new(&color)
            }),
            Some(AlphaRemoval::Drop)
        );
    }

    /// An image with alpha lifted into a subject forwarding alpha keeps it: its code reads it
    /// straight, the UiNode's colour carrying the alpha on. Into any other input, its reader
    /// removes it.
    #[test]
    fn a_subject_forwarding_alpha_removes_none() {
        let image = SlotType::Leaf(
            LeafType::of(ValueType::Color, Form::FUNCTION_OF_A_POSITION_2D).with_alpha(),
        );
        fn read_by_code(slot_type: &SlotType) -> PlugEnd<'_> {
            PlugEnd {
                carrier: Carrier::Code,
                ..PlugEnd::new(slot_type)
            }
        }
        let alpha_removed = |into: &SlotType, lifted_alpha| {
            let offer = allowed(plug(
                read_by_code(&image),
                PlugTo {
                    end: read_by_code(into),
                    lifted_alpha,
                    ..PlugTo::new(into)
                },
            ));
            assert_eq!(offer.application(), Application::Lifted);
            offer.alpha_removal()
        };
        for value_type in [ValueType::Color, ValueType::Number] {
            let subject = single(value_type);
            assert_eq!(
                alpha_removed(&subject, LiftedAlpha::Forwarded),
                None,
                "{value_type:?}"
            );
            assert_eq!(
                alpha_removed(&subject, LiftedAlpha::Removed),
                Some(AlphaRemoval::CompositeOverBlack),
                "{value_type:?}"
            );
        }
    }

    #[test]
    fn an_optional_needs_its_absence_handled_only_when_the_rest_plugs() {
        let optional = |value_type| single(value_type).optional();
        assert_eq!(
            plug(
                PlugEnd::new(&optional(ValueType::Number)),
                PlugTo::new(&single(ValueType::Number))
            ),
            Plug::Refused(Refusal::Types(vec![QuickFix::HandleAbsence]))
        );
        assert_eq!(
            plug(
                PlugEnd::new(&optional(ValueType::Text)),
                PlugTo::new(&single(ValueType::Number))
            ),
            Plug::Refused(Refusal::Types(vec![]))
        );
    }

    /// What the compiler cannot convert value by value, member by member,
    /// is refused rather than let through to fail when compiled.
    #[test]
    fn a_column_or_a_bundle_plugs_only_as_it_is() {
        let column = |value_type| SlotType::column_of(value_type);
        assert_eq!(
            plug(
                PlugEnd::new(&column(ValueType::Integer)),
                PlugTo::new(&column(ValueType::Number))
            ),
            Plug::Refused(Refusal::Types(vec![]))
        );
        assert_eq!(
            plug(
                PlugEnd::new(&column(ValueType::Number)),
                PlugTo::new(&column(ValueType::Number))
            ),
            Plug::Allowed(Offer::NOTHING)
        );
    }

    /// A clamp is only emitted where the source's domain doesn't fit.
    #[test]
    fn a_domain_that_fits_emits_no_clamp() {
        let number = single(ValueType::Number);
        let up_to_ten = Domain::inclusive(0.0, 10.0).unwrap();
        let unit = Domain::inclusive(0.0, 1.0).unwrap();
        let from = |slot_type, domain| PlugEnd {
            domain,
            ..PlugEnd::new(slot_type)
        };
        let to = |slot_type, domain| PlugTo {
            end: from(slot_type, domain),
            ..PlugTo::new(slot_type)
        };
        let into = |domain| Some(FitTarget::Domain(domain));
        assert_eq!(
            fit_of(plug(
                from(&number, Some(&unit)),
                to(&number, Some(&up_to_ten))
            )),
            None
        );
        assert_eq!(
            fit_of(plug(from(&number, None), to(&number, Some(&up_to_ten)))),
            into(up_to_ten)
        );
        let percentage = single(ValueType::Percentage);
        assert_eq!(
            fit_of(plug(
                from(&percentage, None),
                to(&percentage, Some(&up_to_ten))
            )),
            into(up_to_ten),
            "a Percentage may leave [0, 1]"
        );
        let half = Domain::inclusive(0.0, 0.5).unwrap();
        assert_eq!(
            fit_of(plug(from(&number, None), to(&percentage, Some(&half)))),
            into(half)
        );
        let clamp = Conversion {
            fit: Some(Fit::Clamp),
            ..Conversion::default()
        };
        assert_eq!(
            allowed(plug(from(&number, None), to(&number, Some(&up_to_ten)))).default_choice(),
            clamp
        );
        let cycle = Domain::periodic(0.0, 1.0).unwrap();
        assert_eq!(
            allowed(plug(from(&number, None), to(&number, Some(&cycle))))
                .default_choice()
                .fit,
            Some(Fit::Wrap),
            "a wire into a cycle wraps unless its author chooses otherwise"
        );
    }

    #[test]
    fn a_quick_fix_is_written_as_its_command_argument() {
        assert_eq!(
            serde_json::to_value(QuickFix::HandleAbsence).unwrap(),
            QuickFix::HandleAbsence.id()
        );
    }
}
