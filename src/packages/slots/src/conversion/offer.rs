use super::{
    Conversion, FitTarget, PercentageToNumber, RadianceToColor, ResolvedFit, ValueRange,
    ValueTypeStep, WireReading,
};
use crate::{AlphaRemoval, Application, Form, ResolutionSource, SlotId, ValueType};
use std::iter::once;
use utils::{OptionExt, Result, internal_error};

/// A conversion as an op applies it: each part resolved, its fit against its [`FitTarget`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct ResolvedConversion {
    pub alpha: Option<AlphaRemoval>,
    pub value: ResolvedValueConversion,
}

/// What a resolved conversion does to each value once its alpha is gone, in order: its
/// ValueType step, its fit. An image's conversion applies it per pixel.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct ResolvedValueConversion {
    pub value_type_step: Option<ValueTypeStep>,
    /// `None` for no fit, and for one leaving the value as is ([`Fit::AsIs`](super::Fit::AsIs)).
    pub fit: Option<ResolvedFit>,
}

/// What a wire between two slots offers to choose, and converts by
/// default: `plug`'s answer for an allowed plug.
#[derive(Clone, PartialEq, Debug)]
pub struct Offer {
    /// At its default: a subtype's, a number read as a percentage, or a reading the wire may
    /// choose another of.
    value_type_step: Option<ValueTypeStep>,
    /// How the input removes alpha, where a colour with alpha goes into
    /// one without: the wire may remove it another way.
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

/// The ValueTypes a wire converts between, and what it converts into.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct WireValueTypes {
    pub(crate) from: ValueType,
    pub(crate) to: ValueType,
    pub(crate) into: ConvertedInto,
}

/// What a wire converts into, which decides who removes alpha: an input taking a function of a
/// `Position2D` removes it itself.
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

    /// Each part at its default.
    pub fn default_choice(&self) -> Conversion {
        Conversion {
            wire_reading: match self.value_type_step {
                Some(ValueTypeStep::Reading(reading)) => Some(reading),
                Some(
                    ValueTypeStep::Subtype
                    | ValueTypeStep::ShaderStorage
                    | ValueTypeStep::Relabel
                    | ValueTypeStep::Remap(_)
                    | ValueTypeStep::NumberAsLength
                    | ValueTypeStep::EnumPosition(_)
                    | ValueTypeStep::Drawn,
                )
                | None => None,
            },
            alpha: None,
            fit: self.fit_into.as_ref().map(FitTarget::default_fit),
            resolution: None,
        }
    }

    /// What a wire stores when plugged into an input whose control shows `shown_range`: a
    /// percentage read as a number remapped onto that range, copied there so that editing the
    /// input's range later leaves the wire as it was (`318-Percentages of a Range.md`). `None`
    /// where it stores its default.
    pub fn choice_on_plugging(&self, shown_range: ValueRange) -> Option<Conversion> {
        let default = self.default_choice();
        let Some(WireReading::PercentageToNumber(_)) = default.wire_reading else {
            return None;
        };
        Some(Conversion {
            wire_reading: Some(WireReading::PercentageToNumber(PercentageToNumber::Remap(
                shown_range,
            ))),
            ..default
        })
    }

    /// The step converting the ValueType, at its default.
    pub fn value_type_step(&self) -> Option<ValueTypeStep> {
        self.value_type_step
    }

    /// How the input removes alpha, when the wire loses it.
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
        matches!(self.value_type_step, Some(ValueTypeStep::Reading(reading)) if reading.has_choice())
            || self.alpha_removal.is_some()
            || self.fit_into.is_some()
            || self.resolution.is_some()
    }

    /// Whether `choice` chooses among what it offers: each part offered,
    /// its ValueType reading of the same pair of ValueTypes, its fit one its target takes
    /// ([`Fit::fits_into`](super::Fit::fits_into)), its resolution one of its
    /// [`ResolutionOffer::choices`].
    pub fn admits(&self, choice: &Conversion) -> bool {
        let wire_reading_offered = match (self.default_choice().wire_reading, choice.wire_reading) {
            (Some(default), Some(chosen)) => {
                ValueTypeStep::Reading(default).is_same_step_as(&ValueTypeStep::Reading(chosen))
            }
            (None, None) => true,
            (Some(_), None) | (None, Some(_)) => false,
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
        wire_reading_offered
            && fit_offered
            && resolution_offered
            && (choice.alpha.is_none() || self.alpha_removal.is_some())
    }

    /// The conversion a wire storing `stored` applies.
    pub fn applied(&self, stored: Option<&Conversion>) -> Applied {
        match stored {
            None => Applied::Chosen(self.default_choice()),
            Some(stored) if self.admits(stored) => Applied::Chosen(stored.clone()),
            Some(_) => Applied::FellBack(self.default_choice()),
        }
    }

    /// `choice`, which it admits, as an op applies it, its reading resolved
    /// ([`WireReading::resolved_step`]); its resolution is its bake's, never an op's. Errs on a domain holding no value of the target's
    /// ValueType, and as an internal error on a part chosen that it does not offer, or one it
    /// offers left out.
    pub fn resolved(&self, choice: &Conversion) -> Result<ResolvedConversion> {
        let value_types = || {
            self.value_types
                .internal_context("resolving a conversion on a wire converting nothing")
        };
        let value_type_step = match (self.value_type_step, choice.wire_reading) {
            (Some(ValueTypeStep::Reading(_)), Some(reading)) => {
                let WireValueTypes { from, to, .. } = value_types()?;
                Some(reading.resolved_step(from, to)?)
            }
            (offered, None) if !matches!(offered, Some(ValueTypeStep::Reading(_))) => offered,
            (offered, chosen) => {
                return Err(internal_error!(
                    "a wire reading {chosen:?} where {offered:?} is offered"
                ));
            }
        };
        let fit = match (choice.fit, &self.fit_into) {
            (Some(fit), Some(target)) => target.resolved(fit, value_types()?.to)?,
            (None, None) => None,
            (chosen, offered) => {
                return Err(internal_error!("a fit {chosen:?} into {offered:?}"));
            }
        };
        Ok(ResolvedConversion {
            alpha: self
                .alpha_removal
                .map(|removal| choice.alpha.unwrap_or(removal)),
            value: ResolvedValueConversion {
                value_type_step,
                fit,
            },
        })
    }

    /// Whether `choice` converts nothing the compiler does not insert by itself: a subtype's
    /// ([`ValueTypeStep::implicit_between`]), an opacity's white at its alpha, a shape's drawing,
    /// and into an image the input's own alpha removal and its own way of showing `Radiance` as a
    /// `Color` (the default reading), which its encoding conversion applies. Never a number read
    /// as a length or a percentage, a step of its own.
    pub fn is_implicit(&self, choice: &Conversion) -> bool {
        let into_image = matches!(
            self.value_types,
            Some(WireValueTypes {
                into: ConvertedInto::FunctionOfAPosition2D,
                ..
            })
        );
        let alpha_is_implicit = if into_image {
            choice.alpha.is_none()
        } else {
            self.alpha_removal.is_none()
        };
        let value_type_step_is_implicit = match self.value_type_step {
            None | Some(ValueTypeStep::Subtype | ValueTypeStep::Drawn) => true,
            Some(ValueTypeStep::Reading(reading @ WireReading::RadianceToColor(_))) => {
                into_image && choice.wire_reading == Some(reading)
            }
            Some(_) => false,
        };
        // A fit as is only comes with a ValueType step of its own.
        value_type_step_is_implicit && alpha_is_implicit && choice.fit.is_none()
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

    /// Reading the ValueType as `reading` says, and nothing else.
    pub fn of_reading(reading: WireReading) -> Self {
        Self::of_value_type_step(ValueTypeStep::Reading(reading))
    }

    /// How it shows `Radiance` as a `Color`, if it does.
    pub fn radiance_to_color(&self) -> Option<RadianceToColor> {
        match self.value.value_type_step {
            Some(ValueTypeStep::Reading(WireReading::RadianceToColor(radiance_to_color))) => {
                Some(radiance_to_color)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Domain, Fit, Rounding};

    fn value_types(from: ValueType, to: ValueType, into: ConvertedInto) -> WireValueTypes {
        WireValueTypes { from, to, into }
    }

    fn rounding_offer() -> Offer {
        Offer::new(
            Some(ValueTypeStep::Reading(WireReading::NumberToInteger(
                Rounding::Round,
            ))),
            None,
            None,
            value_types(ValueType::Number, ValueType::Integer, ConvertedInto::Value),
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
            value_types(ValueType::Number, ValueType::Number, ConvertedInto::Value),
        );
        assert!(into_unit.resolved(&into_unit.default_choice()).is_ok());
        assert!(into_unit.resolved(&Conversion::default()).is_err());
        let as_is = Conversion {
            fit: Some(Fit::AsIs),
            ..into_unit.default_choice()
        };
        assert!(!into_unit.admits(&as_is), "a domain is never left as is");
        assert!(into_unit.resolved(&as_is).is_err());
        assert!(rounding_offer().resolved(&Conversion::default()).is_err());
    }

    /// A choice stored on a wire survives while the wire still offers it,
    /// and falls back to the default once its types change.
    #[test]
    fn a_stored_choice_falls_back_once_no_longer_offered() {
        let offer = rounding_offer();
        let floor = Conversion {
            wire_reading: Some(WireReading::NumberToInteger(Rounding::Floor)),
            ..Conversion::default()
        };
        assert_eq!(offer.applied(Some(&floor)), Applied::Chosen(floor));
        let remap = Conversion {
            wire_reading: Some(WireReading::PercentageToNumber(PercentageToNumber::AsIs)),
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
                value_types(ValueType::Number, ValueType::Number, ConvertedInto::Value),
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

    /// A value loses its alpha in its conversion, as the input would remove
    /// it unless the wire chose another way; an image's input removes it
    /// itself.
    #[test]
    fn the_input_s_own_alpha_removal_is_applied_unless_another_is_chosen() {
        let offer = |into| {
            Offer::new(
                None,
                Some(AlphaRemoval::Drop),
                None,
                value_types(ValueType::Color, ValueType::Color, into),
            )
        };
        let default = Conversion::default();
        assert_eq!(
            offer(ConvertedInto::Value)
                .resolved(&default)
                .unwrap()
                .alpha,
            Some(AlphaRemoval::Drop)
        );
        assert!(!offer(ConvertedInto::Value).is_implicit(&default));
        assert!(offer(ConvertedInto::FunctionOfAPosition2D).is_implicit(&default));
        let over_black = Conversion {
            alpha: Some(AlphaRemoval::default()),
            ..default
        };
        assert!(!offer(ConvertedInto::FunctionOfAPosition2D).is_implicit(&over_black));
    }

    /// A wire from `Radiance` into a `Color` shows it as its reader
    /// declares by default, which an image's encoding conversion applies by
    /// itself; another choice is the wire's own.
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
        let clamping = offer(Form::FUNCTION_OF_A_POSITION_2D, RadianceToColor::Clamp);
        let default = clamping.default_choice();
        assert_eq!(
            clamping.resolved(&default).unwrap().radiance_to_color(),
            Some(RadianceToColor::Clamp)
        );
        assert!(clamping.is_implicit(&default));
        let tonemap = Conversion {
            wire_reading: Some(WireReading::RadianceToColor(RadianceToColor::Tonemap)),
            ..default
        };
        assert!(!clamping.is_implicit(&tonemap), "the wire's own choice");
        let into_a_value = offer(Form::Value, RadianceToColor::Tonemap);
        assert!(
            !into_a_value.is_implicit(&into_a_value.default_choice()),
            "a value carries no encoding to convert"
        );
    }
}
