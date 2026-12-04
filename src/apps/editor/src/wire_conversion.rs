//! How the editor names what a wire does: the short label on its badge
//! ("function", "round", "0 to 1 -> 2 to 5"), and each conversion choice's name, which
//! the Inspector's dropdowns show too.

use slots::{
    AlphaRemoval, Application, Backdrop, ColorToNumber, Conversion, Domain, DomainFit,
    FrequencyUnit, NormalizedToNumber, Offer, RadianceToColor, Rounding, TimeUnit, TruthThreshold,
    ValueRange, WireReading,
};

/// A choice of a conversion's part, named for a user.
pub trait ChoiceLabel {
    fn label(&self) -> &'static str;
}

/// What the badge of a wire plugging as `offer` offers, `stored` chosen on it, reads: "function"
/// where it passes its source, a Brick, as the function of its role inputs, then the
/// conversion's [`short_label`]; `None` for neither.
pub fn wire_badge(offer: &Offer, stored: Option<&Conversion>) -> Option<String> {
    let passes_a_function =
        (offer.application() == Application::AsFunction).then(|| "function".to_owned());
    let conversion = short_label(offer.applied(stored).conversion(), offer.fit_domain());
    let parts: Vec<String> = passes_a_function.into_iter().chain(conversion).collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// What the wire's badge reads: each part chosen, in the order they apply,
/// a remap into `fit_domain`; `None` for a conversion with nothing chosen
/// (a subtype, an alpha removed as the input removes it).
fn short_label(conversion: &Conversion, fit_domain: Option<&Domain>) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(alpha) = conversion.alpha {
        parts.push(alpha.label().to_owned());
    }
    if let Some(reading) = &conversion.wire_reading {
        parts.push(reading_label(reading));
    }
    if let Some(fit) = conversion.domain_fit {
        parts.push(match fit {
            DomainFit::Remap(range) => match fit_domain.and_then(Domain::range) {
                Some(onto) => format!("{} -> {}", range_label(range), range_label(onto)),
                None => format!("{} remapped", range_label(range)),
            },
            DomainFit::Clamp | DomainFit::Wrap => fit.label().to_owned(),
        });
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

fn reading_label(reading: &WireReading) -> String {
    match reading {
        WireReading::NumberToInteger(rounding) | WireReading::Size2DToImageSize(rounding) => {
            rounding.label().to_owned()
        }
        WireReading::NormalizedToNumber(NormalizedToNumber::Remap(range)) => {
            format!("0 to 1 -> {}", range_label(*range))
        }
        WireReading::NormalizedToNumber(reading) => reading.label().to_owned(),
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

fn range_label(range: ValueRange) -> String {
    format!("{} to {}", range.min.0, range.max.0)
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

impl ChoiceLabel for NormalizedToNumber {
    fn label(&self) -> &'static str {
        match self {
            NormalizedToNumber::AsIs => "as is",
            NormalizedToNumber::Remap(_) => "remapped onto a range",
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
            wire_reading: Some(WireReading::NormalizedToNumber(NormalizedToNumber::Remap(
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
}
