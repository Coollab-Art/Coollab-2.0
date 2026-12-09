//! How the editor names what a wire does: the short label on its badge
//! ("function", "round", "0% to 100% -> 2 to 5"), and each conversion choice's name, which
//! the Inspector's dropdowns show too - where a function is baked at among them.

use crate::number_widget::Shown;
use slots::{
    AlphaRemoval, Backdrop, ColorToNumber, Conversion, Dimension, Fit, FitTarget, FrequencyUnit,
    Offer, PercentageToNumber, PercentageToPercentage, RadianceToColor, ResolutionOffer,
    ResolutionSource, Rounding, TimeUnit, TruthThreshold, ValueRange, ValueType, ValueTypeStep,
    WireReading,
};

/// A choice of a conversion's part, named for a user.
pub trait ChoiceLabel {
    fn label(&self) -> &'static str;
}

/// The badge text of a wire plugging as `offer` offers, `stored` chosen on it, into a UiNode
/// placed in `dimension`: "function" where it `reads_function`, a scene passed as a function, what
/// a number read as a length measures, then the conversion's [`short_label`]; `None` when empty.
pub fn wire_badge(
    offer: &Offer,
    reads_function: bool,
    stored: Option<&Conversion>,
    dimension: Dimension,
) -> Option<String> {
    let function_part = reads_function.then(|| "function".to_owned());
    let length_part = (offer.value_type_step() == Some(ValueTypeStep::NumberAsLength))
        .then(|| length_unit_label(dimension).to_owned());
    let conversion = short_label(offer.applied(stored).conversion(), offer);
    let parts: Vec<String> = (function_part.into_iter())
        .chain(length_part)
        .chain(conversion)
        .collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// What a number wired into a length in `dimension` is a multiple of, for its wire's badge: the
/// one unit of lengths in that dimension (`slots`'s `frame.rs`).
fn length_unit_label(dimension: Dimension) -> &'static str {
    match dimension {
        Dimension::Two => "1 = half the image's height",
        Dimension::Three => "1 = 1 meter",
    }
}

/// What the wire's badge reads: each part chosen, in the order they apply, of a wire plugging as
/// `offer` offers; `None` for a conversion with nothing chosen (a subtype, an alpha removed as
/// the input removes it).
fn short_label(conversion: &Conversion, offer: &Offer) -> Option<String> {
    let (from, to) = (offer.source_value_type(), offer.target_value_type());
    let mut parts = Vec::new();
    if let Some(alpha) = conversion.alpha {
        parts.push(alpha.label().to_owned());
    }
    if let Some(reading) = &conversion.wire_reading {
        parts.push(reading_label(reading, from, to));
    }
    if let Some(fit) = conversion.fit {
        parts.push(match fit {
            // A fit's ranges are both of values of the target's ValueType.
            Fit::Remap(range) => {
                let onto = offer.fit_into().and_then(FitTarget::range);
                remap_label(Some(range), Shown::of(to), onto, Shown::of(to))
            }
            Fit::AsIs | Fit::Clamp | Fit::Wrap => fit.label().to_owned(),
        });
    }
    if let Some(resolution) = &conversion.resolution {
        parts.push(format!("baked at {}", resolution_label(resolution)));
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// Where a function is baked at, `None` for the input's own source, which `offer` falls back from
/// to the render size: "native: the render size".
pub fn resolution_choice_label(
    chosen: Option<&ResolutionSource>,
    offer: &ResolutionOffer,
) -> String {
    match chosen {
        Some(source) => resolution_label(source),
        None => format!("{}: the render size", resolution_label(&offer.default)),
    }
}

/// Where `source` takes a bake's size from: "the render size", "the size of `target`".
fn resolution_label(source: &ResolutionSource) -> String {
    match source {
        ResolutionSource::Native => "native".to_owned(),
        ResolutionSource::FromInput(slot) => format!("the size of `{slot}`"),
        ResolutionSource::RenderSize => "the render size".to_owned(),
        ResolutionSource::HostFootprint => "a texel per footprint".to_owned(),
    }
}

/// `reading`, from a value of `from` into one of `to`.
fn reading_label(reading: &WireReading, from: Option<ValueType>, to: Option<ValueType>) -> String {
    let percentage_range = |value_type: Option<ValueType>| value_type?.percentage_range();
    match reading {
        WireReading::NumberToInteger(rounding) | WireReading::Size2DToImageSize(rounding) => {
            rounding.label().to_owned()
        }
        WireReading::PercentageToNumber(PercentageToNumber::Remap(onto)) => remap_label(
            percentage_range(from),
            Shown::of(from),
            Some(*onto),
            Shown::of(to),
        ),
        WireReading::PercentageToPercentage(PercentageToPercentage::Remap) => remap_label(
            percentage_range(from),
            Shown::of(from),
            percentage_range(to),
            Shown::of(to),
        ),
        WireReading::PercentageToNumber(reading @ PercentageToNumber::AsIs) => {
            reading.label().to_owned()
        }
        WireReading::PercentageToPercentage(reading @ PercentageToPercentage::AsIs) => {
            reading.label().to_owned()
        }
        WireReading::RadianceToColor(reading) => reading.label().to_owned(),
        WireReading::ColorToNumber(reading) => reading.label().to_owned(),
        WireReading::DurationToNumber(TimeUnit::Beats(tempo))
        | WireReading::NumberToDuration(TimeUnit::Beats(tempo))
        | WireReading::TimePointToNumber(TimeUnit::Beats(tempo)) => {
            format!("beats at {} BPM", tempo.in_bpm())
        }
        WireReading::DurationToNumber(unit)
        | WireReading::NumberToDuration(unit)
        | WireReading::TimePointToNumber(unit) => unit.label().to_owned(),
        WireReading::FrequencyToNumber(unit) => unit.label().to_owned(),
        WireReading::BoolToNumber => "0 or 1".to_owned(),
        WireReading::NumberToBool(TruthThreshold(threshold)) => format!("above {}", threshold.0),
    }
}

/// A remap of `from` onto `onto`, each shown as its values are: "0% to 100% -> 2 to 5", an end
/// unknown left out ("onto 2 to 5", "0 to 5 remapped").
fn remap_label(
    from: Option<ValueRange>,
    from_shown: Shown,
    onto: Option<ValueRange>,
    onto_shown: Shown,
) -> String {
    let from = from.map(|from| range_label(from, from_shown));
    let onto = onto.map(|onto| range_label(onto, onto_shown));
    match (from, onto) {
        (Some(from), Some(onto)) => format!("{from} -> {onto}"),
        (None, Some(onto)) => format!("onto {onto}"),
        (Some(from), None) => format!("{from} remapped"),
        (None, None) => "remapped".to_owned(),
    }
}

/// `range`'s ends as `shown` shows them (0.9 as 90% in percent).
pub fn range_label(range: ValueRange, shown: Shown) -> String {
    format!(
        "{} to {}",
        shown.format(range.min.0),
        shown.format(range.max.0)
    )
}

impl ChoiceLabel for Rounding {
    fn label(&self) -> &'static str {
        match self {
            Rounding::Round => "round",
            Rounding::Floor => "floor",
            Rounding::Ceil => "ceil",
        }
    }
}

impl ChoiceLabel for PercentageToNumber {
    fn label(&self) -> &'static str {
        match self {
            PercentageToNumber::AsIs => "as is",
            PercentageToNumber::Remap(_) => "remapped onto a range",
        }
    }
}

impl ChoiceLabel for PercentageToPercentage {
    fn label(&self) -> &'static str {
        match self {
            PercentageToPercentage::Remap => "remapped between their ranges",
            PercentageToPercentage::AsIs => "as is",
        }
    }
}

impl ChoiceLabel for RadianceToColor {
    fn label(&self) -> &'static str {
        match self {
            RadianceToColor::Tonemap => "tonemap (ACES)",
            RadianceToColor::Clamp => "clamp",
        }
    }
}

impl ChoiceLabel for ColorToNumber {
    fn label(&self) -> &'static str {
        match self {
            ColorToNumber::Lightness => "lightness",
            ColorToNumber::Average => "average",
        }
    }
}

impl ChoiceLabel for TimeUnit {
    fn label(&self) -> &'static str {
        match self {
            TimeUnit::Seconds => "seconds",
            TimeUnit::Milliseconds => "milliseconds",
            TimeUnit::Minutes => "minutes",
            TimeUnit::Beats(_) => "beats",
        }
    }
}

impl ChoiceLabel for FrequencyUnit {
    fn label(&self) -> &'static str {
        match self {
            FrequencyUnit::Hertz => "hertz",
            FrequencyUnit::Bpm => "BPM",
        }
    }
}

impl ChoiceLabel for AlphaRemoval {
    fn label(&self) -> &'static str {
        match self {
            AlphaRemoval::Drop => "drop alpha",
            AlphaRemoval::CompositeOver(backdrop) if *backdrop == Backdrop::BLACK => "over black",
            AlphaRemoval::CompositeOver(_) => "over a colour",
        }
    }
}

impl ChoiceLabel for Fit {
    fn label(&self) -> &'static str {
        match self {
            Fit::AsIs => "as is",
            Fit::Clamp => "clamp",
            Fit::Wrap => "wrap",
            Fit::Remap(_) => "remap a range onto it",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::{Plug, PlugEnd, PlugTo, SlotType, plug};

    fn offer(from: ValueType, to: ValueType) -> Offer {
        let (from, to) = (SlotType::single(from), SlotType::single(to));
        match plug(PlugEnd::new(&from), PlugTo::new(&to)) {
            Plug::Allowed(offer) => offer,
            Plug::Refused(refusal) => panic!("refused: {refusal:?}"),
        }
    }

    /// The badge says each part chosen, not the parts the input decides.
    #[test]
    fn a_label_names_each_part_chosen() {
        let into_integer = offer(ValueType::Number, ValueType::Integer);
        let rounding = Conversion {
            wire_reading: Some(WireReading::NumberToInteger(Rounding::Floor)),
            ..Conversion::default()
        };
        assert!(
            short_label(&rounding, &into_integer)
                .unwrap()
                .contains("floor")
        );
        let into_number = offer(ValueType::Percentage, ValueType::Number);
        let remap = Conversion {
            wire_reading: Some(WireReading::PercentageToNumber(PercentageToNumber::Remap(
                ValueRange::new(-2.0, -5.0),
            ))),
            ..Conversion::default()
        };
        let label = short_label(&remap, &into_number).unwrap();
        let (from, onto) = label.split_once("->").unwrap();
        assert!(from.contains("0%") && from.contains("100%"), "{label}");
        assert!(onto.contains("-2") && onto.contains("-5"), "{label}");
        assert!(
            !label.contains("--"),
            "a negative bound reads apart: {label}"
        );
        assert_eq!(short_label(&Conversion::default(), &into_integer), None);
    }

    /// A number read as a length says what 1 is in the dimension it is read in.
    #[test]
    fn a_number_read_as_a_length_names_its_unit() {
        let into_length = offer(ValueType::Number, ValueType::Length);
        let badge = |dimension| wire_badge(&into_length, false, None, dimension).unwrap();
        assert!(badge(Dimension::Two).contains("image"));
        assert!(badge(Dimension::Three).contains("meter"));
        let into_number = offer(ValueType::Number, ValueType::Number);
        assert_eq!(
            wire_badge(&into_number, false, None, Dimension::Three),
            None
        );
    }

    /// A remap between percentages reads in percent, 0.9 as 90%, on both sides.
    #[test]
    fn a_remap_between_percentages_reads_in_percent() {
        let into_percentage = offer(ValueType::SignedPercentage, ValueType::Percentage);
        let label = short_label(&into_percentage.default_choice(), &into_percentage).unwrap();
        let (from, onto) = label.split_once("->").unwrap();
        assert!(from.contains("-100%") && from.contains("100%"), "{label}");
        assert!(onto.contains("0%") && onto.contains("100%"), "{label}");
        assert!(!onto.contains("-100%"), "{label}");
    }
}
