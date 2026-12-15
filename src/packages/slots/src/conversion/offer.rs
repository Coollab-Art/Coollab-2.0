use super::{
    Conversion, FitTarget, PercentageToNumber, PlainType, RadianceToColor, ReadIn, ReadOut,
    ResolvedFit, Rounding, Route, ValueRange, ValueTypeStep,
};
use crate::{AlphaRemoval, Application, Form, ResolutionSource, SlotId, SlotType, ValueType};
use std::iter::once;
use utils::{OptionExt, Result, internal_error};

/// A conversion as an op applies it: each part resolved, its fit against its [`FitTarget`].
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
pub struct ResolvedConversion {
    pub alpha: Option<AlphaRemoval>,
    pub value: ResolvedValueConversion,
}

/// What a resolved conversion does to each value once its alpha is gone, in order: its
/// ValueType step, its fit. A function's conversion, an image's included, applies it to each
/// value it computes.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
pub struct ResolvedValueConversion {
    pub value_type_step: Option<ValueTypeStep>,
    /// `None` for no fit, and for one leaving the value as is ([`Fit::AsIs`](super::Fit::AsIs)).
    pub fit: Option<ResolvedFit>,
}

/// What a wire between two slots offers to choose, and converts by
/// default: `plug`'s answer for an allowed plug.
#[derive(Clone, PartialEq, Debug)]
pub struct Offer {
    /// At its default: a subtype's, a shape drawn, or a route whose halves the wire may choose
    /// another of.
    value_type_step: Option<ValueTypeStep>,
    /// How the input removes alpha, where a colour with alpha goes into one without.
    alpha_removal: Option<AlphaRemoval>,
    /// Where what arrives can leave it.
    fit_into: Option<FitTarget>,
    /// The ValueTypes the wire converts between; `None` for a Bundle, which converts nothing.
    value_types: Option<WireValueTypes>,
    /// How the input's code reads what the wire carries: as it is - a scene passed as a function
    /// included -, lifted, or by the domain rule.
    application: Application,
    /// Where a function it carries into stored data may be baked at instead of the input's own
    /// resolution, where that one falls back.
    resolution: Option<ResolutionOffer>,
}

/// What a wire carrying a function into an input of stored data whose resolution falls back - its
/// producer's own (`ResolutionSource::Native`), which a function has none of, so the render size -
/// offers to bake it at instead: the render size, chosen once and for all, or the size another
/// input of its reader receives (`ResolutionSource::FromInput`).
#[derive(Clone, PartialEq, Debug)]
pub struct ResolutionOffer {
    /// The input's own source, which a wire choosing none bakes at.
    pub default: ResolutionSource,
    /// The reader's inputs of an image's size (`Interface::image_size_inputs`).
    pub size_inputs: Vec<SlotId>,
}

/// The ValueTypes a wire converts between.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct WireValueTypes {
    pub(crate) from: ValueType,
    pub(crate) to: ValueType,
}

/// What a wire converts into: one value, or the values of a function.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ConvertedInto {
    Value,
    /// An ImageFunction or an ImageData, or a function of a `Position2D` to any other ValueType.
    FunctionOfAPosition2D,
    /// The values of a function of anything else than one position, each converted where its
    /// reader's code calls it (a curve of a number read as a function of the age computing an
    /// opacity).
    Function,
}

impl ConvertedInto {
    /// What a wire into a slot of `form` converts into: `None` for a list, which a wire takes
    /// only as it is.
    pub fn of(form: &Form) -> Option<Self> {
        match form {
            Form::Value => Some(ConvertedInto::Value),
            form if form.is_function_of_a_position_2d() => {
                Some(ConvertedInto::FunctionOfAPosition2D)
            }
            Form::Function { .. } => Some(ConvertedInto::Function),
            Form::List => None,
        }
    }
}

/// The conversion a wire applies, from what is stored on it.
#[derive(Clone, PartialEq, Debug)]
pub enum Applied {
    /// What is stored on it, each part at its default where nothing is.
    Chosen(Conversion),
    /// What is stored on it is no longer offered, its types having changed
    /// since: each part back at its default.
    FellBack(Conversion),
}

impl Offer {
    /// Converting nothing: the two slots are of one type.
    pub const NOTHING: Offer = Offer {
        value_type_step: None,
        alpha_removal: None,
        fit_into: None,
        value_types: None,
        application: Application::Direct,
        resolution: None,
    };

    pub(crate) fn new(
        value_type_step: Option<ValueTypeStep>,
        alpha_removal: Option<AlphaRemoval>,
        fit_into: Option<FitTarget>,
        value_types: WireValueTypes,
    ) -> Self {
        Self {
            value_type_step,
            alpha_removal,
            fit_into,
            value_types: Some(value_types),
            application: Application::Direct,
            resolution: None,
        }
    }

    /// It, a function it carries into stored data bakeable at what `resolution` offers.
    pub(crate) fn baked_at(self, resolution: ResolutionOffer) -> Self {
        Self {
            resolution: Some(resolution),
            ..self
        }
    }

    /// Where a function it carries may be baked at, when it offers a choice of it.
    pub fn resolution(&self) -> Option<&ResolutionOffer> {
        self.resolution.as_ref()
    }

    /// It, what the wire carries read by the input's code as `application` says.
    pub(crate) fn applied_as(self, application: Application) -> Self {
        Self {
            application,
            ..self
        }
    }

    /// How the input's code reads what the wire carries.
    pub fn application(&self) -> Application {
        self.application
    }

    /// Each part at its default: a route's halves `None`, a fit the one its target takes by default.
    pub fn default_choice(&self) -> Conversion {
        Conversion {
            read_out: None,
            read_in: None,
            fit: self.fit_into.as_ref().map(FitTarget::default_fit),
            resolution: None,
        }
    }

    /// What a wire stores when plugged into an input whose control shows `shown_range`: a
    /// percentage read as the same numbers remapped onto that range, copied there so that editing
    /// the input's range later leaves the wire as it was (`318-Percentages of a Range.md`). `None`
    /// where it stores its default.
    pub fn choice_on_plugging(&self, shown_range: ValueRange) -> Option<Conversion> {
        let route = self.route()?;
        let into_a_percentage =
            (self.target_value_type()).is_some_and(|to| to.percentage_range().is_some());
        if !matches!(route.read_out, ReadOut::OfRange(_))
            || route.read_in != ReadIn::AsIs
            || into_a_percentage
        {
            return None;
        }
        Some(Conversion {
            read_out: Some(ReadOut::OfRange(PercentageToNumber::Remap(shown_range))),
            ..self.default_choice()
        })
    }

    /// The route it converts by, at its defaults, if it does.
    pub fn route(&self) -> Option<Route> {
        self.value_type_step.as_ref().and_then(ValueTypeStep::route)
    }

    /// The route `choice` takes, each half its own or else the default: `None` where it offers no
    /// route.
    pub fn chosen_route(&self, choice: &Conversion) -> Option<Route> {
        (self.route()).map(|route| route.with_halves(choice.read_out, choice.read_in))
    }

    /// Whether it reads bare numbers as a value measured in the frame's unit (a number as a
    /// `Length`): what 1 is then depends on the dimension the wire is in.
    pub fn measures_bare_numbers(&self) -> bool {
        (self.route().zip(self.value_types))
            .is_some_and(|(route, types)| route.measures_bare_numbers(types.from, types.to))
    }

    /// The step converting the ValueType, at its default.
    pub fn value_type_step(&self) -> Option<ValueTypeStep> {
        self.value_type_step.clone()
    }

    /// How the input removes alpha, when the wire loses it: no choice of the wire's.
    pub fn alpha_removal(&self) -> Option<AlphaRemoval> {
        self.alpha_removal
    }

    /// What a fit fits into, when there is one.
    pub fn fit_into(&self) -> Option<&FitTarget> {
        self.fit_into.as_ref()
    }

    /// The ValueType of what the wire carries; `None` where it converts nothing.
    pub fn source_value_type(&self) -> Option<ValueType> {
        self.value_types.map(|types| types.from)
    }

    /// The ValueType the wire converts into; `None` where it converts nothing.
    pub fn target_value_type(&self) -> Option<ValueType> {
        self.value_types.map(|types| types.to)
    }

    /// Whether it converts nothing at all, whatever is chosen: no ValueType step, no alpha
    /// removed, nothing fitted.
    pub fn converts_nothing(&self) -> bool {
        self.value_type_step.is_none() && self.alpha_removal.is_none() && self.fit_into.is_none()
    }

    /// Whether there is anything to choose.
    pub fn has_choice(&self) -> bool {
        self.route()
            .is_some_and(|route| route.read_out.has_choice() || route.read_in.has_choice())
            || self.fit_into.is_some()
            || self.resolution.is_some()
    }

    /// Whether `choice` chooses among what it offers: each half of its route the same reading as
    /// the default's, its fit one its target takes ([`Fit::fits_into`](super::Fit::fits_into)),
    /// its resolution one of its [`ResolutionOffer::choices`].
    pub fn admits(&self, choice: &Conversion) -> bool {
        let route_offered = match self.route() {
            Some(route) => {
                (choice.read_out)
                    .is_none_or(|read_out| read_out.is_same_reading_as(&route.read_out))
                    && (choice.read_in)
                        .is_none_or(|read_in| read_in.is_same_reading_as(&route.read_in))
            }
            None => choice.read_out.is_none() && choice.read_in.is_none(),
        };
        let fit_offered = match (&self.fit_into, choice.fit) {
            (Some(target), Some(fit)) => fit.fits_into(target),
            (None, None) => true,
            (Some(_), None) | (None, Some(_)) => false,
        };
        let resolution_offered = match (&self.resolution, &choice.resolution) {
            (_, None) => true,
            (Some(offer), Some(_)) => offer.choices().contains(&choice.resolution),
            (None, Some(_)) => false,
        };
        route_offered && fit_offered && resolution_offered
    }

    /// The conversion a wire storing `stored` applies.
    pub fn applied(&self, stored: Option<&Conversion>) -> Applied {
        match stored {
            None => Applied::Chosen(self.default_choice()),
            Some(stored) if self.admits(stored) => Applied::Chosen(stored.clone()),
            Some(_) => Applied::FellBack(self.default_choice()),
        }
    }

    /// `choice`, which it admits, as an op applies it, each half of its route its own or else the
    /// default; its resolution is its bake's, never an op's. Errs on a domain holding no value of
    /// the target's ValueType, and as an internal error on a part chosen that it does not offer,
    /// or one it offers left out.
    pub fn resolved(&self, choice: &Conversion) -> Result<ResolvedConversion> {
        let value_types = || {
            self.value_types
                .internal_context("resolving a conversion on a wire converting nothing")
        };
        if !self.admits(choice) {
            return Err(internal_error!(
                "a wire reading {:?} then {:?} where {:?} is offered",
                choice.read_out,
                choice.read_in,
                self.value_type_step
            ));
        }
        let value_type_step = match self.chosen_route(choice) {
            Some(route) => Some(ValueTypeStep::Route(route)),
            None => self.value_type_step.clone(),
        };
        let fit = match (choice.fit, &self.fit_into) {
            (Some(fit), Some(target)) => target.resolved(fit, value_types()?.to)?,
            (None, None) => None,
            (chosen, offered) => {
                return Err(internal_error!("a fit {chosen:?} into {offered:?}"));
            }
        };
        Ok(ResolvedConversion {
            alpha: self.alpha_removal,
            value: ResolvedValueConversion {
                value_type_step,
                fit,
            },
        })
    }
}

impl ResolutionOffer {
    /// Each source a wire may choose, `None` for the input's own: that one, the render size, then
    /// each input of an image's size.
    pub fn choices(&self) -> Vec<Option<ResolutionSource>> {
        once(None)
            .chain(once(Some(ResolutionSource::RenderSize)))
            .chain(
                (self.size_inputs.iter().cloned())
                    .map(|slot| Some(ResolutionSource::FromInput(slot))),
            )
            .collect()
    }
}

impl Applied {
    pub fn conversion(&self) -> &Conversion {
        match self {
            Applied::Chosen(conversion) | Applied::FellBack(conversion) => conversion,
        }
    }

    pub fn fell_back(&self) -> bool {
        matches!(self, Applied::FellBack(_))
    }
}

impl ResolvedConversion {
    /// Converting the ValueType alone.
    pub fn of_value_type_step(step: ValueTypeStep) -> Self {
        Self {
            alpha: None,
            value: ResolvedValueConversion {
                value_type_step: Some(step),
                fit: None,
            },
        }
    }

    /// The plan a single value of `from` takes into `to` that no wire chose, for a graph built
    /// without wires: a subtype's ([`ValueTypeStep::implicit_between`]).
    pub fn implicit_between(from: &SlotType, to: &SlotType) -> Option<Self> {
        ValueTypeStep::implicit_between(from, to).map(Self::of_value_type_step)
    }

    /// Whether it converts nothing: no alpha removed, no ValueType step, no fit.
    pub fn converts_nothing(&self) -> bool {
        *self == Self::default()
    }

    /// Reading the ValueType through `route`, and nothing else.
    pub fn of_route(route: Route) -> Self {
        Self::of_value_type_step(ValueTypeStep::Route(route))
    }

    /// A `Number` read as an `Integer`, rounded as `rounding` says, and nothing else.
    pub fn number_rounded(rounding: Rounding) -> Self {
        Self::of_route(Route {
            through: PlainType::Number,
            read_out: ReadOut::AsIs,
            read_in: ReadIn::Rounded(rounding),
        })
    }

    /// `Radiance` shown as a `Color` as `reading` says, and nothing else.
    pub fn radiance_shown_as_color(reading: RadianceToColor) -> Self {
        Self::of_route(Route {
            through: PlainType::Vector4,
            read_out: ReadOut::AsIs,
            read_in: ReadIn::ShownAsColor(reading),
        })
    }

    /// How it shows `Radiance` as a `Color`, if it does.
    pub fn radiance_to_color(&self) -> Option<RadianceToColor> {
        match self.value.value_type_step.as_ref()?.route()?.read_in {
            ReadIn::ShownAsColor(radiance_to_color) => Some(radiance_to_color),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ColorSpaceId, Domain, Fit, Rounding};

    fn value_types(from: ValueType, to: ValueType) -> WireValueTypes {
        WireValueTypes { from, to }
    }

    fn rounding_offer() -> Offer {
        Offer::new(
            ValueTypeStep::between(&ValueType::Number, &Form::Value, &ValueType::Integer),
            None,
            None,
            value_types(ValueType::Number, ValueType::Integer),
        )
    }

    /// A part chosen that the offer does not offer, or one it offers left out, is an error, never
    /// a conversion silently applied without it.
    #[test]
    fn resolving_never_drops_a_part() {
        let into_unit = Offer::new(
            None,
            None,
            Some(FitTarget::Domain(Domain::UNIT)),
            value_types(ValueType::Number, ValueType::Number),
        );
        assert!(into_unit.resolved(&into_unit.default_choice()).is_ok());
        assert!(into_unit.resolved(&Conversion::default()).is_err());
        let as_is = Conversion {
            fit: Some(Fit::AsIs),
            ..into_unit.default_choice()
        };
        assert!(!into_unit.admits(&as_is), "a domain is never left as is");
        assert!(into_unit.resolved(&as_is).is_err());
        let rounding = rounding_offer();
        assert!(
            rounding.resolved(&Conversion::default()).is_ok(),
            "a half left out is its default"
        );
        let colour_channels = Conversion {
            read_out: Some(ReadOut::Channels(ColorSpaceId::Srgb)),
            ..Conversion::default()
        };
        assert!(rounding.resolved(&colour_channels).is_err());
    }

    /// A choice stored on a wire survives while the wire still offers it,
    /// and falls back to the default once its types change.
    #[test]
    fn a_stored_choice_falls_back_once_no_longer_offered() {
        let offer = rounding_offer();
        let floor = Conversion {
            read_in: Some(ReadIn::Rounded(Rounding::Floor)),
            ..Conversion::default()
        };
        assert_eq!(offer.applied(Some(&floor)), Applied::Chosen(floor));
        let remap = Conversion {
            read_out: Some(ReadOut::OfRange(PercentageToNumber::AsIs)),
            ..Conversion::default()
        };
        assert!(offer.applied(Some(&remap)).fell_back());
        assert_eq!(offer.applied(None), Applied::Chosen(offer.default_choice()));
    }

    #[test]
    fn a_wrap_falls_back_into_a_domain_open_at_one_end() {
        let into = |domain| {
            Offer::new(
                None,
                None,
                Some(FitTarget::Domain(domain)),
                value_types(ValueType::Number, ValueType::Number),
            )
        };
        let wrap = Conversion {
            fit: Some(Fit::Wrap),
            ..Conversion::default()
        };
        assert_eq!(
            into(Domain::UNIT).applied(Some(&wrap)),
            Applied::Chosen(wrap.clone())
        );
        assert!(into(Domain::NON_NEGATIVE).applied(Some(&wrap)).fell_back());
    }

    /// Its wire removes alpha as the input removes it, which no wire chooses.
    #[test]
    fn the_input_s_own_alpha_removal_is_applied() {
        let offer = Offer::new(
            None,
            Some(AlphaRemoval::Drop),
            None,
            value_types(ValueType::Color, ValueType::Color),
        );
        assert!(!offer.has_choice());
        let default = offer.resolved(&Conversion::default()).unwrap();
        assert_eq!(default.alpha, Some(AlphaRemoval::Drop));
        assert!(!default.converts_nothing());
    }

    /// A wire from `Radiance` into a `Color` shows it as its reader declares by default, unless
    /// the wire chooses another way, whatever it converts into.
    #[test]
    fn radiance_is_shown_as_its_reader_declares_unless_the_wire_chooses() {
        use crate::{Form, LeafType, Plug, PlugEnd, PlugTo, SlotType, plug};
        let offer = |form: Form, radiance_to_color| {
            let stored = |value_type| SlotType::Leaf(LeafType::of(value_type, form.clone()));
            let to = stored(ValueType::Color);
            let reader = PlugTo {
                radiance_to_color,
                ..PlugTo::new(&to)
            };
            let Plug::Allowed(offer) = plug(PlugEnd::new(&stored(ValueType::Radiance)), reader)
            else {
                panic!("`Radiance` plugs into a `Color`");
            };
            offer
        };
        for form in [Form::Value, Form::FUNCTION_OF_A_POSITION_2D] {
            let clamping = offer(form, RadianceToColor::Clamp);
            let default = clamping.default_choice();
            assert_eq!(
                clamping.resolved(&default).unwrap().radiance_to_color(),
                Some(RadianceToColor::Clamp)
            );
            let tonemap = Conversion {
                read_in: Some(ReadIn::ShownAsColor(RadianceToColor::Tonemap)),
                ..default
            };
            assert_eq!(
                clamping.resolved(&tonemap).unwrap().radiance_to_color(),
                Some(RadianceToColor::Tonemap)
            );
        }
    }
}
