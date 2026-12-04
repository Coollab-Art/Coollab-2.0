//! How the editor names what a wire does: the short label on its badge
//! ("function", "round", "onto 2 to 5"), and each conversion choice's name, which
//! the Inspector's dropdowns show too.

use slots::{
    AlphaRemoval, Backdrop, ColorToNumber, Conversion, DomainFit, FitInto, FrequencyUnit, Offer,
    PercentageToNumber, RadianceToColor, Rounding, TimeUnit, TruthThreshold, ValueRange,
    WireReading,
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
    let conversion = short_label(offer.applied(stored).conversion(), offer.fit_into());
    let parts: Vec<String> = function_part.into_iter().chain(conversion).collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// What the wire's badge reads: each part chosen, in the order they apply,
/// a remap into `fit_into`; `None` for a conversion with nothing chosen
/// (a subtype, an alpha removed as the input removes it).
fn short_label(conversion: &Conversion, fit_into: Option<&FitInto>) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(alpha) = conversion.alpha {
        parts.push(alpha.label().to_owned());
    }
    if let Some(reading) = &conversion.wire_reading {
        parts.push(reading_label(reading));
    }
    if let Some(fit) = conversion.domain_fit {
        parts.push(match fit {
            DomainFit::Remap(range) => {
                let from_percentage = fit_into.is_some_and(remaps_a_percentage);
                let shown = range_label(range, from_percentage);
                match fit_into.and_then(FitInto::range) {
                    Some(onto) => {
                        let into_percentage =
                            matches!(fit_into, Some(FitInto::PercentageRange { .. }));
                        format!("{shown} -> {}", range_label(onto, into_percentage))
                    }
                    None => format!("{shown} remapped"),
                }
            }
            DomainFit::AsIs | DomainFit::Clamp | DomainFit::Wrap => fit.label().to_owned(),
        });
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

fn reading_label(reading: &WireReading) -> String {
    match reading {
        WireReading::NumberToInteger(rounding) | WireReading::Size2DToImageSize(rounding) => {
            rounding.label().to_owned()
        }
        WireReading::PercentageToNumber(PercentageToNumber::Remap(range)) => {
            format!("onto {}", range_label(*range, false))
        }
        WireReading::PercentageToNumber(reading) => reading.label().to_owned(),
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

/// Whether a remap into `fit_into` maps a range of percentages, from the other percentage.
pub fn remaps_a_percentage(fit_into: &FitInto) -> bool {
    matches!(fit_into, FitInto::PercentageRange { from: Some(_), .. })
}

/// `range`'s ends, `in_percent` for a range of percentages (0.9 as 90%).
fn range_label(range: ValueRange, in_percent: bool) -> String {
    let end = |end: f64| match in_percent {
        true => format!(
            "{}%",
            egui::emath::format_with_decimals_in_range(end * 100.0, 0..=4)
        ),
        false => end.to_string(),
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
            DomainFit::AsIs => "as is",
            DomainFit::Clamp => "clamp",
            DomainFit::Wrap => "wrap",
            DomainFit::Remap(_) => "remap a range onto it",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The badge says each part chosen, not the parts the input decides.
    #[test]
    fn a_label_names_each_part_chosen() {
        let rounding = Conversion {
            wire_reading: Some(WireReading::NumberToInteger(Rounding::Floor)),
            ..Conversion::default()
        };
        assert!(short_label(&rounding, None).unwrap().contains("floor"));
        let remap = Conversion {
            wire_reading: Some(WireReading::PercentageToNumber(PercentageToNumber::Remap(
                ValueRange::new(-2.0, -5.0),
            ))),
            ..Conversion::default()
        };
        let label = short_label(&remap, None).unwrap();
        assert!(label.contains("-2") && label.contains("-5"));
        assert!(
            !label.contains("--"),
            "a negative bound reads apart: {label}"
        );
        assert_eq!(short_label(&Conversion::default(), None), None);
    }

    /// A remap between percentages reads in percent, 0.9 as 90%.
    #[test]
    fn a_remap_between_percentages_reads_in_percent() {
        let remap = Conversion {
            domain_fit: Some(DomainFit::Remap(ValueRange::new(-1.0, 0.9))),
            ..Conversion::default()
        };
        let fit_into = FitInto::PercentageRange {
            range: ValueRange::new(0.0, 1.0),
            from: Some(ValueRange::new(-1.0, 1.0)),
        };
        let label = short_label(&remap, Some(&fit_into)).unwrap();
        assert!(label.contains("-100%") && label.contains("90%") && label.contains("100%"));
    }
}
