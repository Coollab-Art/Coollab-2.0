use crate::{AlphaRemoval, Application, Bound, Domain, EnumValueBridge, Form, SlotType, ValueType};
use serde::{Deserialize, Serialize};
use std::mem::discriminant;
use utils::{FloatBits, OptionExt, Result, internal_error, user_error};

/// The conversion chosen on a wire: what it does to what it carries, beyond
/// passing it on, in the parts its [`Offer`] offers, each carrying only its
/// own choices, so an invalid pair can't be written. Applied in order: the
/// alpha step, the ValueType conversion, the domain fit. See
/// `264-Wire Conversions.md`.
#[derive(
    Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
pub struct Conversion {
    /// Present when its offer reads one ValueType as another.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wire_reading: Option<WireReading>,
    /// How a colour with alpha loses it, where it does: `None` for the way
    /// the input it goes into removes it (`Offer::alpha_removal`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha: Option<AlphaRemoval>,
    /// Present when what arrives can leave the target's domain, or the range of the
    /// percentage it takes ([`FitInto`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain_fit: Option<DomainFit>,
}

/// A value of one ValueType read as another, the way a wire chooses: one
/// variant per pair of ValueTypes, each with only its own choices, the first one
/// listed being the default.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub enum WireReading {
    NumberToInteger(Rounding),
    /// A percentage of a range (`Percentage`, `SignedPercentage`) read as a `Number`: remapped
    /// onto the range the input shows by default, where it has both ends (`PlugTo::shown_range`).
    PercentageToNumber(PercentageToNumber),
    /// `Radiance` shown as a `Color`: a creative choice, as the reader
    /// declares (`Accepts::radiance_to_color`), tonemapped by default. Into
    /// an image, the encoding conversion applies it, as an alpha step.
    RadianceToColor(RadianceToColor),
    /// A `Color` or `Radiance` read as one number, a `Color` widened to
    /// `Radiance` first.
    ColorToNumber(ColorToNumber),
    DurationToNumber(TimeUnit),
    TimePointToNumber(TimeUnit),
    FrequencyToNumber(FrequencyUnit),
    /// Each axis rounded, then at least 1.
    Size2DToImageSize(Rounding),
    /// 1 for true, 0 for false ([`bool_as_number`]), into a kind of number
    /// a Bool is no subtype of (`Integer`, `Percentage`): into a `Number`,
    /// it is a subtype.
    BoolToNumber,
    /// True above the threshold ([`number_as_bool`]).
    NumberToBool(TruthThreshold),
}

/// What a conversion op does to a value's ValueType.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ValueTypeStep {
    /// The single sensible conversion, which the user is never asked about
    /// (`SlotType::is_subtype_of`).
    Subtype,
    /// Into the ValueType a shader stores it as, though it is no subtype (a date
    /// in a `vec4`, an enum in an `int`): inserted by the compiler alone for
    /// a uniform field, never offered on a wire.
    ShaderStorage,
    /// A number, or the other percentage, read as a percentage of a range (`Percentage`,
    /// `SignedPercentage`): the same value, which a fit may bring into the percentage's range
    /// ([`FitInto::PercentageRange`]).
    AsPercentage,
    /// A bare number read as a `Length`, the same value, taken in the provisional scene units
    /// (`LengthUnit::SceneUnits`): a length of 1 is half the image's height. Only a number into a
    /// length, never back, which would forget its unit. See `315-Lifting and the Domain Rule.md`.
    // TODO(Slots) step 5b's unit design (`Length Unit.md`) decides which unit a bare number is
    // taken in, replacing this one rule.
    NumberAsLength,
    /// An enum of a Rust type into the position of its label among the type's labels
    /// (`EnumValueBridge::labels`), its int ignored, so a value saved before the options were
    /// reordered still selects its option: inserted by the code that knows the type, never
    /// offered on a wire. Errs on a label that is no option. See `86-Enum Value Model.md`.
    EnumPosition(&'static [&'static str]),
    /// As a wire reads it.
    Reading(WireReading),
    /// A `SignedDistance` shown as a `Color` - or as any colour ValueType one is a subtype of, a
    /// `Radiance`: its shape drawn, white inside, transparent outside, antialiased over one pixel
    /// (`fwidth`). Never asked about, as a subtype; only from a function of a position, a pixel
    /// giving the antialiasing its width.
    Drawn,
}

#[derive(
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Debug,
    Default,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
    strum::EnumIter,
)]
pub enum Rounding {
    #[default]
    Round,
    Floor,
    Ceil,
}

#[derive(
    Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
pub enum PercentageToNumber {
    /// 0.7 stays 0.7: the default into an input showing no range with both ends.
    #[default]
    AsIs,
    /// The percentage's range ([`ValueType::percentage_range`]) mapped onto a range the wire owns,
    /// the one the input shows until edited on the wire.
    Remap(ValueRange),
}

/// See `271-Color and Radiance.md`.
#[derive(
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Debug,
    Default,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
    strum::EnumIter,
)]
pub enum RadianceToColor {
    /// ACES fitted (Stephen Hill's fit of the RRT and ODT), in linear light.
    // TODO(Color) other tonemap operators, as a parameter of this one.
    #[default]
    Tonemap,
    /// Each channel into [0, 1], a highlight's hue shifting as it clips.
    Clamp,
}

/// Read in linear light.
#[derive(
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Debug,
    Default,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
    strum::EnumIter,
)]
pub enum ColorToNumber {
    /// Rec. 709's ([`REC_709_LUMINANCE_WEIGHTS`]).
    #[default]
    Luminance,
    Average,
}

/// The weights of linear red, green and blue summing into a colour's luminance, Rec. 709's: the
/// one source of every luminance computed, on the CPU and in a shader.
pub const REC_709_LUMINANCE_WEIGHTS: [f32; 3] = [0.2126, 0.7152, 0.0722];

#[derive(
    Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
pub enum TimeUnit {
    #[default]
    Seconds,
    Milliseconds,
    Minutes,
    /// Beats at a tempo, which the wire owns.
    Beats(Tempo),
}

/// Beats per minute.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Tempo(pub FloatBits<f64>);

/// The number above which a number reads as true.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TruthThreshold(pub FloatBits<f64>);

#[derive(
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Debug,
    Default,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
    strum::EnumIter,
)]
pub enum FrequencyUnit {
    #[default]
    Hertz,
    /// Beats per minute: 60 per hertz.
    Bpm,
}

/// How a value is brought into the target's domain, or the range of the percentage it takes.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub enum DomainFit {
    /// Left out of it, as it is: only out of a percentage's range ([`FitInto::PercentageRange`]),
    /// never a domain.
    AsIs,
    Clamp,
    /// Around the domain, as a phase wraps: only into a bounded one.
    Wrap,
    /// A range the wire owns mapped linearly onto the domain: only a bounded
    /// one. A remap owns its range.
    Remap(ValueRange),
}

/// What a [`DomainFit`] fits a value into.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum FitInto {
    /// The input's domain, declared or its ValueType's, which no value leaves: a wrap round a
    /// cycle by default, a clamp otherwise ([`DomainFit::default_for`]).
    Domain(Domain),
    /// The range of the percentage the input takes ([`ValueType::percentage_range`]), which a
    /// value may stay out of: as is by default, or remapped from `from`, the range of the
    /// other percentage it comes from, by default when it does.
    PercentageRange {
        range: ValueRange,
        from: Option<ValueRange>,
    },
}

/// A finite span `min..=max`: a remap's, or a soft range with both ends.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ValueRange {
    pub min: FloatBits<f64>,
    pub max: FloatBits<f64>,
}

/// `value * scale + offset`: a remap, worked out once for every reader.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Affine {
    pub scale: FloatBits<f64>,
    pub offset: FloatBits<f64>,
}

/// A conversion as an op applies it: each part resolved, its domain fit
/// against the target's domain.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct ResolvedConversion {
    pub alpha: Option<AlphaRemoval>,
    pub value: ResolvedValueConversion,
}

/// What a resolved conversion does to each value once its alpha is gone, its
/// ValueType step then its domain fit: an image's conversion applies it per pixel.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct ResolvedValueConversion {
    pub value_type_step: Option<ValueTypeStep>,
    pub domain_fit: Option<ResolvedDomainFit>,
}

/// A domain fit resolved against the domain it fits into, its numbers worked out
/// once: what a value's conversion and an image's per pixel both apply.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ResolvedDomainFit {
    /// Into `min..=max`, an open end infinite.
    Clamp {
        min: FloatBits<f64>,
        max: FloatBits<f64>,
    },
    /// Around `start..start + period`.
    Wrap {
        start: FloatBits<f64>,
        period: FloatBits<f64>,
    },
    /// A range mapped onto the domain.
    Remap(Affine),
}

/// What a wire between two slots offers to choose, and converts by
/// default: `plug`'s answer for an allowed plug.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Offer {
    /// At its default: a subtype's, a number read as a percentage, or a reading the wire may
    /// choose another of.
    value_type_step: Option<ValueTypeStep>,
    /// How the input removes alpha, where a colour with alpha goes into
    /// one without: the wire may remove it another way.
    alpha_removal: Option<AlphaRemoval>,
    /// The target's domain or the range of its percentage, where what arrives can leave it.
    fit_into: Option<FitInto>,
    /// What the wire converts into: the target's ValueType, as a single value or an image;
    /// `None` for a Bundle, which converts nothing.
    target: Option<(ValueType, ConvertedInto)>,
    /// How the input's code reads what the wire carries: as it is, lifted, at its value, or a
    /// Brick passed as a function.
    application: Application,
}

/// What a wire converts into, which decides who removes alpha: an image's
/// input removes it itself.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ConvertedInto {
    Value,
    Image,
}

impl ConvertedInto {
    /// What a wire into a slot of `form` converts into: `None` for any other form than a single
    /// value or an image, which a wire takes only as it is.
    pub fn of(form: &Form) -> Option<Self> {
        match form {
            Form::Value => Some(ConvertedInto::Value),
            form if form.is_image() => Some(ConvertedInto::Image),
            Form::Function { .. } | Form::List => None,
        }
    }
}

/// The conversion a wire applies, from what is stored on it.
#[derive(Clone, Copy, PartialEq, Debug)]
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
        target: None,
        application: Application::Direct,
    };

    pub(crate) fn new(
        value_type_step: Option<ValueTypeStep>,
        alpha_removal: Option<AlphaRemoval>,
        fit_into: Option<FitInto>,
        target: (ValueType, ConvertedInto),
    ) -> Self {
        Self {
            value_type_step,
            alpha_removal,
            fit_into,
            target: Some(target),
            application: Application::Direct,
        }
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
                    | ValueTypeStep::AsPercentage
                    | ValueTypeStep::NumberAsLength
                    | ValueTypeStep::EnumPosition(_)
                    | ValueTypeStep::Drawn,
                )
                | None => None,
            },
            alpha: None,
            domain_fit: self.fit_into.as_ref().map(FitInto::default_fit),
        }
    }

    /// The step converting the ValueType, at its default.
    pub fn value_type_step(&self) -> Option<ValueTypeStep> {
        self.value_type_step
    }

    /// How the input removes alpha, when the wire loses it.
    pub fn alpha_removal(&self) -> Option<AlphaRemoval> {
        self.alpha_removal
    }

    /// What a fit fits into, when it has a fit.
    pub fn fit_into(&self) -> Option<&FitInto> {
        self.fit_into.as_ref()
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
    }

    /// Whether `choice` chooses among what it offers: each part offered,
    /// its ValueType reading of the same pair of ValueTypes, its fit one of what it fits into
    /// offers ([`FitInto::admits`]).
    pub fn admits(&self, choice: &Conversion) -> bool {
        let wire_reading_offered = match (self.default_choice().wire_reading, choice.wire_reading) {
            (Some(default), Some(chosen)) => {
                ValueTypeStep::Reading(default).is_same_step_as(&ValueTypeStep::Reading(chosen))
            }
            (None, None) => true,
            (Some(_), None) | (None, Some(_)) => false,
        };
        let fit_offered = match (&self.fit_into, choice.domain_fit) {
            (Some(fit_into), Some(fit)) => fit_into.admits(&fit),
            (None, None) => true,
            (Some(_), None) | (None, Some(_)) => false,
        };
        wire_reading_offered
            && fit_offered
            && (choice.alpha.is_none() || self.alpha_removal.is_some())
    }

    /// The conversion a wire storing `stored` applies.
    pub fn applied(&self, stored: Option<&Conversion>) -> Applied {
        match stored {
            None => Applied::Chosen(self.default_choice()),
            Some(stored) if self.admits(stored) => Applied::Chosen(*stored),
            Some(_) => Applied::FellBack(self.default_choice()),
        }
    }

    /// `choice`, which it admits, as an op applies it. Errs on a domain
    /// holding no value of the target's ValueType.
    pub fn resolved(&self, choice: &Conversion) -> Result<ResolvedConversion> {
        let value_type_step = match (self.value_type_step, choice.wire_reading) {
            (Some(ValueTypeStep::Reading(_)), Some(reading)) => {
                Some(ValueTypeStep::Reading(reading))
            }
            (offered, _) => offered,
        };
        let domain_fit = match (choice.domain_fit, &self.fit_into, self.target) {
            (Some(DomainFit::AsIs) | None, _, _) => None,
            (Some(fit), Some(fit_into), Some((value_type, _))) => Some(ResolvedDomainFit::new(
                fit,
                &fit_into.domain()?,
                value_type,
            )?),
            (Some(_), _, _) => return Err(internal_error!("a domain fit into no domain")),
        };
        Ok(ResolvedConversion {
            alpha: self
                .alpha_removal
                .map(|removal| choice.alpha.unwrap_or(removal)),
            value: ResolvedValueConversion {
                value_type_step,
                domain_fit,
            },
        })
    }

    /// Whether `choice` converts nothing the compiler does not insert by itself: a subtype's
    /// ([`ValueTypeStep::implicit_between`]), a shape's drawing, and into an image the input's own
    /// alpha removal and its own way of showing `Radiance` as a `Color` (the default reading),
    /// which its encoding conversion applies. Never a number read as a length or a percentage, a
    /// step of its own.
    pub fn is_implicit(&self, choice: &Conversion) -> bool {
        let into_image = matches!(self.target, Some((_, ConvertedInto::Image)));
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
        value_type_step_is_implicit
            && alpha_is_implicit
            && matches!(choice.domain_fit, None | Some(DomainFit::AsIs))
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
                domain_fit: None,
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

impl ValueTypeStep {
    /// An enum of `T` into the position of its label among `T`'s variants.
    pub fn enum_position<T: EnumValueBridge>() -> Self {
        ValueTypeStep::EnumPosition(T::labels())
    }

    /// The step from a value of `from` to one of another ValueType, `to`, a
    /// reading at its default; `None` when no step makes sense. A ValueType
    /// reaching an entry through a subtype (`Integer` into `Percentage`,
    /// through `Number`) takes that entry. Never `ShaderStorage`, which only
    /// the runtime knows. `Drawn` whatever the forms, which only a function of a position
    /// may take (`plug`).
    pub fn between(from: &ValueType, to: &ValueType) -> Option<ValueTypeStep> {
        if from.is_subtype_of(to) {
            return Some(ValueTypeStep::Subtype);
        }
        if *from == ValueType::SignedDistance
            && (*to == ValueType::Color || ValueType::Color.is_subtype_of(to))
        {
            return Some(ValueTypeStep::Drawn);
        }
        let reaches = |value_type: ValueType| from.is_subtype_of(&value_type);
        let reading = match to {
            ValueType::Integer | ValueType::Percentage | ValueType::SignedPercentage
                if reaches(ValueType::Bool) =>
            {
                WireReading::BoolToNumber
            }
            ValueType::Bool if reaches(ValueType::SignedPercentage) => {
                WireReading::NumberToBool(TruthThreshold::SIGNED)
            }
            ValueType::Bool if reaches(ValueType::Number) || reaches(ValueType::Percentage) => {
                WireReading::NumberToBool(TruthThreshold::DEFAULT)
            }
            ValueType::Number
                if reaches(ValueType::Percentage) || reaches(ValueType::SignedPercentage) =>
            {
                WireReading::PercentageToNumber(PercentageToNumber::default())
            }
            ValueType::Number | ValueType::Percentage
                if reaches(ValueType::Radiance) && !reaches(ValueType::Number) =>
            {
                WireReading::ColorToNumber(ColorToNumber::default())
            }
            ValueType::Percentage | ValueType::SignedPercentage
                if reaches(ValueType::Number) || from.percentage_range().is_some() =>
            {
                return Some(ValueTypeStep::AsPercentage);
            }
            ValueType::Integer if reaches(ValueType::Number) => {
                WireReading::NumberToInteger(Rounding::default())
            }
            ValueType::Length if reaches(ValueType::Number) => {
                return Some(ValueTypeStep::NumberAsLength);
            }
            ValueType::Color if reaches(ValueType::Radiance) => {
                WireReading::RadianceToColor(RadianceToColor::default())
            }
            ValueType::Number if reaches(ValueType::Duration) => {
                WireReading::DurationToNumber(TimeUnit::default())
            }
            ValueType::Number if reaches(ValueType::TimePoint) => {
                WireReading::TimePointToNumber(TimeUnit::default())
            }
            ValueType::Number if reaches(ValueType::Frequency) => {
                WireReading::FrequencyToNumber(FrequencyUnit::default())
            }
            ValueType::ImageSize if reaches(ValueType::Size2D) => {
                WireReading::Size2DToImageSize(Rounding::default())
            }
            _ => return None,
        };
        Some(ValueTypeStep::Reading(reading))
    }

    /// The step a single value of `from` takes into `to` that no one is asked about, which a
    /// compiler inserts by itself: a subtype's, both optional or neither. `None` for any other
    /// pair - a number read as a length too, which a number that may be negative reaches through a
    /// fit into the length's domain, chosen on its wire ([`Offer::is_implicit`]).
    pub fn implicit_between(from: &SlotType, to: &SlotType) -> Option<ValueTypeStep> {
        (from.single_value_type().is_some()
            && to.single_value_type().is_some()
            && from.is_optional() == to.is_optional()
            && from.is_subtype_of(to))
        .then_some(ValueTypeStep::Subtype)
    }

    /// Whether it is the same step as `other`, whatever each one chooses.
    pub fn is_same_step_as(&self, other: &ValueTypeStep) -> bool {
        match (self, other) {
            (ValueTypeStep::Reading(reading), ValueTypeStep::Reading(other)) => {
                discriminant(reading) == discriminant(other)
            }
            (step, other) => discriminant(step) == discriminant(other),
        }
    }
}

impl DomainFit {
    /// What brings a value into `domain` unless someone chose otherwise (a
    /// wire's author): a wrap round a cycle, a clamp into anything else.
    pub fn default_for(domain: &Domain) -> Self {
        if domain.is_periodic() {
            DomainFit::Wrap
        } else {
            DomainFit::Clamp
        }
    }
}

impl FitInto {
    /// Its fit unless the wire chooses another.
    pub fn default_fit(&self) -> DomainFit {
        match self {
            FitInto::Domain(domain) => DomainFit::default_for(domain),
            FitInto::PercentageRange {
                from: Some(from), ..
            } => DomainFit::Remap(*from),
            FitInto::PercentageRange { from: None, .. } => DomainFit::AsIs,
        }
    }

    /// Whether `fit` can fit into it: a wrap and a remap need both ends, and only a value out
    /// of a percentage's range may stay as it is.
    pub fn admits(&self, fit: &DomainFit) -> bool {
        match (self, fit) {
            (FitInto::Domain(_), DomainFit::AsIs) => false,
            (FitInto::Domain(_), DomainFit::Clamp) => true,
            (FitInto::Domain(domain), DomainFit::Wrap | DomainFit::Remap(_)) => domain.is_bounded(),
            (FitInto::PercentageRange { .. }, _) => true,
        }
    }

    /// Every fit it admits, a remap's from `remap_from`.
    pub fn choices(&self, remap_from: ValueRange) -> Vec<DomainFit> {
        [
            DomainFit::AsIs,
            DomainFit::Clamp,
            DomainFit::Wrap,
            DomainFit::Remap(remap_from),
        ]
        .into_iter()
        .filter(|fit| self.admits(fit))
        .collect()
    }

    /// Its two ends, when it has both.
    pub fn range(&self) -> Option<ValueRange> {
        match self {
            FitInto::Domain(domain) => domain.range(),
            FitInto::PercentageRange { range, .. } => Some(*range),
        }
    }

    /// The domain a fit into it resolves against.
    fn domain(&self) -> Result<Domain> {
        match self {
            FitInto::Domain(domain) => Ok(*domain),
            FitInto::PercentageRange { range, .. } => Domain::inclusive(range.min.0, range.max.0),
        }
    }
}

impl ResolvedDomainFit {
    /// `fit` into `domain`, for a value of `value_type`: an excluded bound
    /// clamps one `f32` step inside it, the coarsest precision reading it, and
    /// an integer to the whole values inside, among which it wraps. Errs on a
    /// domain holding none of them, on a wrap or a remap into a domain
    /// open at one end, which `FitInto::admits` rules out, and on `AsIs`, which fits nothing.
    pub fn new(fit: DomainFit, domain: &Domain, value_type: ValueType) -> Result<Self> {
        let is_integer = value_type.is_integer();
        let (mut min, mut max) = (
            match domain.min() {
                Bound::Unbounded => f64::NEG_INFINITY,
                Bound::Inclusive(FloatBits(min)) => min,
                Bound::Exclusive(FloatBits(min)) => f64::from((min as f32).next_up()),
            },
            match domain.max() {
                Bound::Unbounded => f64::INFINITY,
                Bound::Inclusive(FloatBits(max)) => max,
                Bound::Exclusive(FloatBits(max)) => f64::from((max as f32).next_down()),
            },
        );
        if is_integer {
            (min, max) = (min.ceil(), max.floor());
        }
        if min > max {
            return Err(user_error!("no {value_type:?} value is in {domain:?}")
                .fix("widen the input's range in its scene"));
        }
        let unbounded = || internal_error!("a {fit:?} fit into {domain:?}, open at one end");
        Ok(match fit {
            DomainFit::AsIs => {
                return Err(internal_error!("a value left as is resolved into a fit"));
            }
            DomainFit::Clamp => ResolvedDomainFit::Clamp {
                min: FloatBits(min),
                max: FloatBits(max),
            },
            DomainFit::Wrap => {
                let range = domain.range().ok_or_else(unbounded)?;
                let period = if is_integer {
                    max - min + 1.
                } else {
                    range.max.0 - range.min.0
                };
                if period > 0. {
                    ResolvedDomainFit::Wrap {
                        start: FloatBits(min),
                        period: FloatBits(period),
                    }
                } else {
                    ResolvedDomainFit::Clamp {
                        min: FloatBits(min),
                        max: FloatBits(max),
                    }
                }
            }
            DomainFit::Remap(range) => {
                if !domain.is_bounded() {
                    return Err(unbounded());
                }
                ResolvedDomainFit::Remap(range.onto(min, max))
            }
        })
    }

    /// `value` fitted.
    pub fn fitted(self, value: f64) -> f64 {
        match self {
            ResolvedDomainFit::Clamp { min, max } => value.max(min.0).min(max.0),
            ResolvedDomainFit::Wrap { start, period } => {
                start.0 + (value - start.0).rem_euclid(period.0)
            }
            ResolvedDomainFit::Remap(affine) => affine.applied(value),
        }
    }
}

impl ValueRange {
    pub fn new(min: f64, max: f64) -> Self {
        Self {
            min: FloatBits(min),
            max: FloatBits(max),
        }
    }

    /// [0, 1] mapped onto it.
    pub fn from_unit(&self) -> Affine {
        Affine::new(self.max.0 - self.min.0, self.min.0)
    }

    /// Each value of it at the same place in `min..=max`: `min` when it is
    /// a single point.
    pub fn onto(&self, min: f64, max: f64) -> Affine {
        let span = self.max.0 - self.min.0;
        if span == 0. {
            return Affine::new(0., min);
        }
        let scale = (max - min) / span;
        Affine::new(scale, min - self.min.0 * scale)
    }
}

impl Affine {
    pub fn new(scale: f64, offset: f64) -> Self {
        Self {
            scale: FloatBits(scale),
            offset: FloatBits(offset),
        }
    }

    pub fn applied(self, value: f64) -> f64 {
        value * self.scale.0 + self.offset.0
    }
}

impl PercentageToNumber {
    /// What it maps a percentage of `from` by: `None` as is. Errs on a remap from a ValueType that
    /// is no percentage of a range.
    pub fn remap_from(self, from: ValueType) -> Result<Option<Affine>> {
        match self {
            PercentageToNumber::AsIs => Ok(None),
            PercentageToNumber::Remap(onto) => {
                let percentage_range = from.percentage_range().with_internal_context(|| {
                    format!("remapping a {from:?}, which is no percentage of a range")
                })?;
                Ok(Some(percentage_range.onto(onto.min.0, onto.max.0)))
            }
        }
    }
}

impl Tempo {
    /// What a wire reading beats starts at.
    pub const DEFAULT: Tempo = Tempo(FloatBits(120.));

    pub fn in_bpm(self) -> f64 {
        self.0.0
    }
}

impl WireReading {
    /// Whether the wire may read it another way: all but a bool as a kind of
    /// number it is no subtype of, which it reads the one way there is.
    pub fn has_choice(&self) -> bool {
        match self {
            WireReading::BoolToNumber => false,
            WireReading::NumberToInteger(_)
            | WireReading::PercentageToNumber(_)
            | WireReading::RadianceToColor(_)
            | WireReading::ColorToNumber(_)
            | WireReading::DurationToNumber(_)
            | WireReading::TimePointToNumber(_)
            | WireReading::FrequencyToNumber(_)
            | WireReading::Size2DToImageSize(_)
            | WireReading::NumberToBool(_) => true,
        }
    }
}

impl TruthThreshold {
    pub const DEFAULT: TruthThreshold = TruthThreshold(FloatBits(0.5));
    /// The middle of -1 to 1: a signed value is true when positive.
    pub const SIGNED: TruthThreshold = TruthThreshold(FloatBits(0.));
}

/// 1 for true, 0 for false.
pub fn bool_as_number(value: bool) -> f64 {
    if value { 1. } else { 0. }
}

/// A number as a bool: true above `threshold`.
pub fn number_as_bool(number: f64, threshold: TruthThreshold) -> bool {
    number > threshold.0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolved_fit(fit: DomainFit, domain: Domain, value_type: ValueType) -> ResolvedDomainFit {
        ResolvedDomainFit::new(fit, &domain, value_type).unwrap()
    }

    fn number_fit(fit: DomainFit, min: f64, max: f64) -> ResolvedDomainFit {
        resolved_fit(fit, Domain::inclusive(min, max).unwrap(), ValueType::Number)
    }

    #[test]
    fn a_remap_maps_its_bounds_onto_the_domain() {
        let remap = number_fit(DomainFit::Remap(ValueRange::new(-1., 1.)), 2., 6.);
        assert_eq!(remap.fitted(-1.), 2.);
        assert_eq!(remap.fitted(0.), 4.);
        assert_eq!(remap.fitted(1.), 6.);
    }

    /// A negative value wraps from the top, as a phase does, not
    /// mirrored around 0 as `%` would.
    #[test]
    fn a_negative_value_wraps_from_the_top() {
        let wrap = number_fit(DomainFit::Wrap, 0., 1.);
        assert!((wrap.fitted(-0.25) - 0.75).abs() < 1e-12);
        assert!((wrap.fitted(1.25) - 0.25).abs() < 1e-12);
        let whole = resolved_fit(
            DomainFit::Wrap,
            Domain::inclusive(0., 9.).unwrap(),
            ValueType::Integer,
        );
        assert_eq!(whole.fitted(-1.), 9., "an integer wraps among 0..=9");
        assert_eq!(whole.fitted(10.), 0.);
    }

    #[test]
    fn a_clamp_stays_inside_an_excluded_bound() {
        let below_one = Domain::new(Bound::inclusive(0.), Bound::exclusive(1.)).unwrap();
        let clamped = resolved_fit(DomainFit::Clamp, below_one, ValueType::Number).fitted(3.);
        assert!(clamped < 1. && clamped > 0.99);
        assert!((clamped as f32) < 1., "still inside once an f32");
        let remapped = resolved_fit(
            DomainFit::Remap(ValueRange::new(0., 2.)),
            below_one,
            ValueType::Number,
        );
        assert!(remapped.fitted(2.) < 1., "a remap lands inside too");
    }

    /// An integer is clamped to the whole values inside the domain, never
    /// rounded out of it afterwards.
    #[test]
    fn an_integer_clamps_to_the_whole_values_inside() {
        let half = Domain::inclusive(0., 0.5).unwrap();
        assert_eq!(
            resolved_fit(DomainFit::Clamp, half, ValueType::Integer).fitted(3.),
            0.
        );
        let none = Domain::inclusive(0.2, 0.8).unwrap();
        assert!(ResolvedDomainFit::new(DomainFit::Clamp, &none, ValueType::Integer).is_err());
    }

    #[test]
    fn a_wrap_into_a_domain_open_at_one_end_is_refused() {
        assert!(
            ResolvedDomainFit::new(DomainFit::Wrap, &Domain::NON_NEGATIVE, ValueType::Number)
                .is_err()
        );
    }

    fn rounding_offer() -> Offer {
        Offer::new(
            Some(ValueTypeStep::Reading(WireReading::NumberToInteger(
                Rounding::Round,
            ))),
            None,
            None,
            (ValueType::Integer, ConvertedInto::Value),
        )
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
                Some(FitInto::Domain(domain)),
                (ValueType::Number, ConvertedInto::Value),
            )
        };
        let wrap = Conversion {
            domain_fit: Some(DomainFit::Wrap),
            ..Conversion::default()
        };
        assert_eq!(
            into(Domain::UNIT).applied(Some(&wrap)),
            Applied::Chosen(wrap)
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
                (ValueType::Color, into),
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
        assert!(offer(ConvertedInto::Image).is_implicit(&default));
        let over_black = Conversion {
            alpha: Some(AlphaRemoval::default()),
            ..default
        };
        assert!(!offer(ConvertedInto::Image).is_implicit(&over_black));
    }

    /// A wire's conversion is saved in a project: its form must not move.
    #[test]
    fn a_conversion_reads_back_as_it_was_written() {
        let conversion = Conversion {
            wire_reading: Some(WireReading::DurationToNumber(TimeUnit::Beats(
                Tempo::DEFAULT,
            ))),
            alpha: Some(AlphaRemoval::Drop),
            domain_fit: Some(DomainFit::Remap(ValueRange::new(2., 5.))),
        };
        let json = serde_json::to_string(&conversion).unwrap();
        assert_eq!(
            serde_json::from_str::<Conversion>(&json).unwrap(),
            conversion
        );
        assert_eq!(
            serde_json::from_str::<Conversion>(r#"{"domain_fit":{"Remap":{"min":2.0,"max":5.0}}}"#)
                .unwrap()
                .domain_fit,
            Some(DomainFit::Remap(ValueRange::new(2., 5.))),
            "a range is two plain numbers"
        );
        assert_eq!(
            serde_json::from_str::<Conversion>("{}").unwrap(),
            Conversion::default()
        );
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
        let clamping = offer(Form::IMAGE, RadianceToColor::Clamp);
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

    #[test]
    fn a_number_is_true_above_the_threshold() {
        assert!(number_as_bool(0.6, TruthThreshold::DEFAULT));
        assert!(!number_as_bool(0.5, TruthThreshold::DEFAULT), "not at it");
        assert!(!number_as_bool(0.4, TruthThreshold::DEFAULT));
        assert!(number_as_bool(0.1, TruthThreshold(FloatBits(0.))));
        assert!(!number_as_bool(-1., TruthThreshold(FloatBits(0.))));
    }

    /// A signed distance is drawn as a colour, and read as no number: negative inside, it is no
    /// `Length` either.
    #[test]
    fn a_signed_distance_is_drawn_as_a_colour_and_is_no_length() {
        assert!(!ValueType::SignedDistance.is_subtype_of(&ValueType::Length));
        assert_eq!(
            ValueTypeStep::between(&ValueType::SignedDistance, &ValueType::Length),
            None
        );
        assert_eq!(
            ValueTypeStep::between(&ValueType::SignedDistance, &ValueType::Color),
            Some(ValueTypeStep::Drawn)
        );
        assert_eq!(
            ValueTypeStep::between(&ValueType::SignedDistance, &ValueType::Radiance),
            Some(ValueTypeStep::Drawn)
        );
    }

    /// A bare number, or what reaches one by a subtype, is read as a length; a length is never
    /// read back as a number, nor a number as a position.
    #[test]
    fn a_number_is_read_as_a_length_one_way() {
        for from in [ValueType::Number, ValueType::Integer, ValueType::Index] {
            assert_eq!(
                ValueTypeStep::between(&from, &ValueType::Length),
                Some(ValueTypeStep::NumberAsLength),
                "from {from:?}"
            );
        }
        assert_eq!(
            ValueTypeStep::between(&ValueType::Length, &ValueType::Number),
            None
        );
        assert_eq!(
            ValueTypeStep::between(&ValueType::Percentage, &ValueType::Length),
            None,
            "a Percentage reaches a Number only through a reading"
        );
        assert_eq!(
            ValueTypeStep::between(&ValueType::Vector2, &ValueType::Position2D),
            None
        );
    }

    /// Only a subtype of single values is implicit, never losing an optional's absence: a number
    /// read as a length is not, the compiler not knowing whether it may be negative.
    #[test]
    fn only_a_subtype_of_single_values_is_implicit() {
        use crate::LeafType;
        let single = SlotType::single;
        assert_eq!(
            ValueTypeStep::implicit_between(
                &single(ValueType::Integer),
                &single(ValueType::Number)
            ),
            Some(ValueTypeStep::Subtype)
        );
        assert_eq!(
            ValueTypeStep::implicit_between(&single(ValueType::Number), &single(ValueType::Length)),
            None
        );
        assert_eq!(
            ValueTypeStep::implicit_between(
                &single(ValueType::Integer).optional(),
                &single(ValueType::Number)
            ),
            None
        );
        assert_eq!(
            ValueTypeStep::implicit_between(
                &single(ValueType::Integer),
                &single(ValueType::Number).optional()
            ),
            None
        );
        let image = |value_type| SlotType::Leaf(LeafType::of(value_type, Form::IMAGE));
        assert_eq!(
            ValueTypeStep::implicit_between(&image(ValueType::Integer), &image(ValueType::Number)),
            None,
            "an image's is its conversion's"
        );
    }

    /// `Number < Color < Radiance`; `Radiance` reaches a `Color` only
    /// through a reading, the tonemap by default, a clamp on request.
    #[test]
    fn light_into_a_display_colour_is_read_not_a_subtype() {
        assert_eq!(
            ValueTypeStep::between(&ValueType::Number, &ValueType::Radiance),
            Some(ValueTypeStep::Subtype)
        );
        assert_eq!(
            ValueTypeStep::between(&ValueType::Color, &ValueType::Radiance),
            Some(ValueTypeStep::Subtype)
        );
        assert_eq!(
            ValueTypeStep::between(&ValueType::Radiance, &ValueType::Color),
            Some(ValueTypeStep::Reading(WireReading::RadianceToColor(
                RadianceToColor::Tonemap
            )))
        );
        assert_eq!(
            ValueTypeStep::between(&ValueType::Radiance, &ValueType::Number),
            Some(ValueTypeStep::Reading(WireReading::ColorToNumber(
                ColorToNumber::Luminance
            )))
        );
    }
}
