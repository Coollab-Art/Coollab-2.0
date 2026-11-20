//! How the editor shows the conversion a wire applies: the short label on
//! its badge ("round", "0-1 -> 2-5"), and its editor in the Inspector, each
//! part offering the choices of its own variant only.

use slots::{
    AlphaRemoval, Backdrop, Bound, ColorToNumber, ColorToSdrColor, Conversion, Domain, DomainFit,
    FrequencyUnit, KindConversion, NormalizedToNumber, Rounding, Tempo, TimeUnit, ValueRange,
};

/// What the wire's badge reads: each part chosen, in the order they apply;
/// `None` for one converting nothing a user chooses (a subtype).
pub fn short_label(conversion: &Conversion, target_domain: Option<&Domain>) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(alpha) = conversion.alpha {
        parts.push(alpha_label(alpha).to_owned());
    }
    if let Some(kind) = conversion.kind.as_ref().and_then(kind_label) {
        parts.push(kind);
    }
    if let Some(domain) = conversion.domain {
        parts.push(domain_label(domain, target_domain));
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

fn kind_label(kind: &KindConversion) -> Option<String> {
    Some(match kind {
        KindConversion::Subtype | KindConversion::Stored => return None,
        KindConversion::NumberToInteger(rounding) | KindConversion::Size2DToImageSize(rounding) => {
            rounding_label(*rounding).to_owned()
        }
        KindConversion::NormalizedToNumber(NormalizedToNumber::AsIs) => "as is".to_owned(),
        KindConversion::NormalizedToNumber(NormalizedToNumber::Remap(range)) => {
            format!("0-1 -> {}", range_label(*range))
        }
        KindConversion::ColorToSdrColor(ColorToSdrColor::Clamp) => "clamp".to_owned(),
        KindConversion::ColorToSdrColor(ColorToSdrColor::Tonemap) => "tonemap".to_owned(),
        KindConversion::ColorToNumber(ColorToNumber::Luminance) => "luminance".to_owned(),
        KindConversion::ColorToNumber(ColorToNumber::Average) => "average".to_owned(),
        KindConversion::DurationToNumber(unit) | KindConversion::TimePointToNumber(unit) => {
            time_unit_label(*unit)
        }
        KindConversion::FrequencyToNumber(FrequencyUnit::Hertz) => "Hz".to_owned(),
        KindConversion::FrequencyToNumber(FrequencyUnit::Bpm) => "BPM".to_owned(),
    })
}

pub fn rounding_label(rounding: Rounding) -> &'static str {
    match rounding {
        Rounding::Round => "round",
        Rounding::Floor => "floor",
        Rounding::Ceil => "ceil",
    }
}

fn time_unit_label(unit: TimeUnit) -> String {
    match unit {
        TimeUnit::Seconds => "s".to_owned(),
        TimeUnit::Milliseconds => "ms".to_owned(),
        TimeUnit::Minutes => "min".to_owned(),
        TimeUnit::Beats(Tempo(bpm)) => format!("beats at {bpm} BPM"),
    }
}

fn alpha_label(alpha: AlphaRemoval) -> &'static str {
    match alpha {
        AlphaRemoval::Drop => "drop alpha",
        AlphaRemoval::CompositeOver(backdrop) if is_black(backdrop) => "over black",
        AlphaRemoval::CompositeOver(_) => "over a colour",
    }
}

fn domain_label(fit: DomainFit, target_domain: Option<&Domain>) -> String {
    match fit {
        DomainFit::Clamp => "clamp".to_owned(),
        DomainFit::Wrap => "wrap".to_owned(),
        DomainFit::Remap(range) => match target_domain.and_then(domain_range) {
            Some(onto) => format!("{} -> {}", range_label(range), range_label(onto)),
            None => format!("{} remapped", range_label(range)),
        },
    }
}

fn range_label(range: ValueRange) -> String {
    format!("{}-{}", range.min, range.max)
}

pub fn is_black(backdrop: Backdrop) -> bool {
    backdrop.red == 0.0 && backdrop.green == 0.0 && backdrop.blue == 0.0
}

/// The two ends of `domain`, when it has both.
pub fn domain_range(domain: &Domain) -> Option<ValueRange> {
    let value = |bound: Bound| match bound {
        Bound::Unbounded => None,
        Bound::Inclusive(value) | Bound::Exclusive(value) => Some(value),
    };
    Some(ValueRange {
        min: value(domain.min())?,
        max: value(domain.max())?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The badge says each part chosen, not the parts a subtype has.
    #[test]
    fn a_label_names_each_part_chosen() {
        let rounding = Conversion {
            kind: Some(KindConversion::NumberToInteger(Rounding::Floor)),
            ..Conversion::default()
        };
        assert!(short_label(&rounding, None).unwrap().contains("floor"));
        let remap = Conversion {
            kind: Some(KindConversion::NormalizedToNumber(
                NormalizedToNumber::Remap(ValueRange { min: 2.0, max: 5.0 }),
            )),
            ..Conversion::default()
        };
        let label = short_label(&remap, None).unwrap();
        assert!(label.contains('2') && label.contains('5'));
        let subtype = Conversion {
            kind: Some(KindConversion::Subtype),
            ..Conversion::default()
        };
        assert_eq!(short_label(&subtype, None), None);
    }
}
