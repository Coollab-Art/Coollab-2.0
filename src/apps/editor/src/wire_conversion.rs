//! How the editor names what a wire does: the short label on its badge
//! ("function", "round", "0% to 100% -> 2 to 5"), and each conversion choice's name, which
//! the Inspector's dropdowns show too.

use crate::number_widget::Shown;
use slots::{
    AlphaRemoval, Backdrop, ColorToNumber, Conversion, DomainFit, FrequencyUnit, Offer,
    PercentageFit, PercentageToNumber, PercentageToPercentage, RadianceToColor, Rounding,
    TimeUnit, TruthThreshold, ValueRange, ValueType, WireReading,
};

/// A choice of a conversion's part, named for a user.
pub trait ChoiceLabel {
    fn label(&self) -> &'static str;
}

/// The badge text of a wire plugging as `offer` offers, `stored` chosen on it: "function" where
/// it `reads_function`, a Brick passed as a function, then the conversion's [`short_label`];
/// `None` when empty.
pub fn wire_badge(
    offer: &Offer,
    reads_function: bool,
    stored: Option<&Conversion>,
) -> Option<String> {
    let function_part = reads_function.then(|| "function".to_owned());
    let conversion = short_label(offer.applied(stored).conversion(), offer);
    let parts: Vec<String> = function_part.into_iter().chain(conversion).collect();
    (!parts.is_empty()).then(|| parts.join(", "))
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
    if let Some(fit) = conversion.domain_fit {
        parts.push(match fit {
            DomainFit::Remap(range) => {
                remap_label(range, offer.fit_into().and_then(|domain| domain.range()), to)
            }
            DomainFit::Clamp | DomainFit::Wrap => fit.label().to_owned(),
        });
    }
    if let Some(fit) = conversion.percentage_fit {
        parts.push(match fit {
            PercentageFit::Remap(range) => remap_label(range, offer.percentage_fit_into(), to),
            PercentageFit::AsIs | PercentageFit::Clamp | PercentageFit::Wrap => {
                fit.label().to_owned()
            }
        });
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// `reading`, from a value of `from` into one of `to`.
fn reading_label(
    reading: &WireReading,
    from: Option<ValueType>,
    to: Option<ValueType>,
) -> String {
    let percentage_range = |value_type: Option<ValueType>| value_type?.percentage_range();
    match reading {
        WireReading::NumberToInteger(rounding) | WireReading::Size2DToImageSize(rounding) => {
            rounding.label().to_owned()
        }
        WireReading::PercentageToNumber(PercentageToNumber::Remap(onto)) => {
            remap_label_between(percentage_range(from), from, *onto, to)
        }
        WireReading::PercentageToPercentage(PercentageToPercentage::Remap) => {
            match percentage_range(to) {
                Some(onto) => remap_label_between(percentage_range(from), from, onto, to),
                None => PercentageToPercentage::Remap.label().to_owned(),
            }
        }
        WireReading::PercentageToNumber(reading @ PercentageToNumber::AsIs) => {
            reading.label().to_owned()
        }
        WireReading::PercentageToPercentage(reading @ PercentageToPercentage::AsIs) => {
            reading.label().to_owned()
        }
        WireReading::RadianceToColor(reading) => reading.label().to_owned(),
        WireReading::ColorToNumber(reading) => reading.label().to_owned(),
        WireReading::DurationToNumber(TimeUnit::Beats(tempo))
        | WireReading::TimePointToNumber(TimeUnit::Beats(tempo)) => {
            format!("beats at {} BPM", tempo.in_bpm())
        }
        WireReading::DurationToNumber(unit) | WireReading::TimePointToNumber(unit) => {
            unit.label().to_owned()
        }
        WireReading::FrequencyToNumber(unit) => unit.label().to_owned(),
        WireReading::BoolToNumber => "0 or 1".to_owned(),
        WireReading::NumberToBool(TruthThreshold(threshold)) => format!("above {}", threshold.0),
    }
}

/// A fit's remap of `from` onto `onto`, both ranges of values of `value_type`, which the fit
/// takes and gives: "0 to 5 -> 0% to 100%"; "0 to 5 remapped" where `onto` has no two ends.
fn remap_label(from: ValueRange, onto: Option<ValueRange>, value_type: Option<ValueType>) -> String {
    match onto {
        Some(onto) => remap_label_between(Some(from), value_type, onto, value_type),
        None => format!("{} remapped", range_label(from, value_type)),
    }
}

/// `from`, of values of `from_type`, onto `onto`, of values of `onto_type`: "0% to 100% -> 2 to
/// 5", or "onto 2 to 5" where `from` is unknown.
fn remap_label_between(
    from: Option<ValueRange>,
    from_type: Option<ValueType>,
    onto: ValueRange,
    onto_type: Option<ValueType>,
) -> String {
    let onto = range_label(onto, onto_type);
    match from {
        Some(from) => format!("{} -> {onto}", range_label(from, from_type)),
        None => format!("onto {onto}"),
    }
}

/// `range`'s ends as a value of `value_type` shows them (0.9 as 90% for a percentage).
pub fn range_label(range: ValueRange, value_type: Option<ValueType>) -> String {
    let shown = value_type.map_or(Shown::AsIs, Shown::of);
    let end = |end: f64| match shown {
        // Rounded: `* 100` leaves float noise, 0.07 * 100 being 7.000000000000001.
        Shown::InPercent => format!(
            "{}%",
            egui::emath::format_with_decimals_in_range(end * 100.0, 0..=4)
        ),
        Shown::AsIs => end.to_string(),
    };
    format!("{} to {}", end(range.min.0), end(range.max.0))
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
            ColorToNumber::Luminance => "luminance",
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

impl ChoiceLabel for DomainFit {
    fn label(&self) -> &'static str {
        match self {
            DomainFit::Clamp => "clamp",
            DomainFit::Wrap => "wrap",
            DomainFit::Remap(_) => "remap a range onto it",
        }
    }
}

impl ChoiceLabel for PercentageFit {
    fn label(&self) -> &'static str {
        match self {
            PercentageFit::AsIs => "as is",
            PercentageFit::Clamp => "clamp",
            PercentageFit::Wrap => "wrap",
            PercentageFit::Remap(_) => "remap a range onto it",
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
        assert!(short_label(&rounding, &into_integer).unwrap().contains("floor"));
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
