//! Durations written for people: `13m 41s 280ms` shown, `2m 30` typed.

use crate::{Result, ResultExt, user_error};

const NANOSECONDS_PER_SECOND: i64 = 1_000_000_000;

/// Whether [`format_duration`] shows the milliseconds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Milliseconds {
    /// Always, zero-padded: a width that stays put while the time runs.
    Always,
    /// Only where there are some.
    WhenNonZero,
}

/// `nanoseconds` as days, hours, minutes and seconds, as many as its magnitude needs (`41s`,
/// `13m 41s`, `2h 03m 41s`, `1d 02h 03m 41s`), the leading unit unpadded, then its milliseconds
/// as `milliseconds` says (` 280ms`).
pub fn format_duration(nanoseconds: i64, milliseconds: Milliseconds) -> String {
    let sign = if nanoseconds < 0 { "-" } else { "" };
    let magnitude = nanoseconds.unsigned_abs();
    let seconds = magnitude / NANOSECONDS_PER_SECOND.unsigned_abs();
    let millis = (magnitude / 1_000_000) % 1000;
    let (minutes, hours, days) = (seconds / 60, seconds / 3600, seconds / 86_400);
    let whole = if days > 0 {
        format!(
            "{days}d {:02}h {:02}m {:02}s",
            hours % 24,
            minutes % 60,
            seconds % 60
        )
    } else if hours > 0 {
        format!("{hours}h {:02}m {:02}s", minutes % 60, seconds % 60)
    } else if minutes > 0 {
        format!("{minutes}m {:02}s", seconds % 60)
    } else {
        format!("{seconds}s")
    };
    match milliseconds {
        Milliseconds::Always => format!("{sign}{whole} {millis:03}ms"),
        Milliseconds::WhenNonZero if millis == 0 => format!("{sign}{whole}"),
        Milliseconds::WhenNonZero if seconds == 0 => format!("{sign}{millis}ms"),
        Milliseconds::WhenNonZero => format!("{sign}{whole} {millis}ms"),
    }
}

/// The duration `text` says, in nanoseconds: numbers each followed by a unit (`4w 8d 13h 47s
/// 318ms`), spaces anywhere, decimals, a sign per number (`3m-2s` is 178 s), a number with none
/// taking the sign of the one before (`-2m 05s` is -125 s, as it is shown). A number with no
/// unit is in seconds at first, and after a unit in the next smaller one (`1m 30` is 90 s).
/// Errors on a number it can't read, a unit it doesn't know, or nothing.
pub fn parse_duration(text: &str) -> Result<i64> {
    let is_number = |c: char| c.is_ascii_digit() || matches!(c, '.' | '+' | '-');
    let mut seconds = 0.0;
    let mut implicit = Unit::Second;
    let mut negative = false;
    let mut rest = text.trim();
    if rest.is_empty() {
        return Err(user_error!("no duration was typed").fix("type one, like `2m 30s`"));
    }
    while !rest.is_empty() {
        let number_end = rest
            .find(|c: char| !is_number(c) && !c.is_whitespace())
            .unwrap_or(rest.len());
        let number: String = rest[..number_end]
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        rest = &rest[number_end..];
        let word_end = rest.find(is_number).unwrap_or(rest.len());
        let word = rest[..word_end].trim().to_lowercase();
        rest = &rest[word_end..];
        if number.is_empty() {
            return Err(
                user_error!("`{word}` in the duration `{text}` has no number before it")
                    .fix("type numbers each followed by a unit, like `2m 30s`"),
            );
        }
        match number.chars().next() {
            Some('-') => negative = true,
            Some('+') => negative = false,
            _ => {}
        }
        let magnitude: f64 = (number.trim_start_matches(['+', '-']).parse())
            .with_context(|| format!("`{number}` in the duration `{text}` is no number"))
            .fix("type numbers each followed by a unit, like `2m 30s`")?;
        let unit = match word.as_str() {
            "" => implicit,
            word => Unit::named(word).ok_or_else(|| {
                user_error!("`{word}` in the duration `{text}` is no unit")
                    .fix("use ms, s, m, h, d, w, month or y")
            })?,
        };
        let sign = if negative { -1. } else { 1. };
        seconds += sign * magnitude * unit.seconds();
        implicit = unit.next_smaller();
    }
    Ok((seconds * NANOSECONDS_PER_SECOND as f64).round() as i64)
}

#[derive(Clone, Copy)]
enum Unit {
    Microsecond,
    Millisecond,
    Second,
    Minute,
    Hour,
    Day,
    Week,
    Month,
    Year,
}

impl Unit {
    fn named(word: &str) -> Option<Self> {
        Some(match word {
            "us" | "µs" | "microsecond" | "microseconds" => Unit::Microsecond,
            "ms" | "milli" | "millis" | "millisecond" | "milliseconds" => Unit::Millisecond,
            "s" | "sec" | "secs" | "second" | "seconds" => Unit::Second,
            "m" | "min" | "mins" | "minute" | "minutes" => Unit::Minute,
            "h" | "hour" | "hours" => Unit::Hour,
            "d" | "day" | "days" => Unit::Day,
            "w" | "week" | "weeks" => Unit::Week,
            "month" | "months" => Unit::Month,
            "y" | "year" | "years" => Unit::Year,
            _ => return None,
        })
    }

    fn seconds(self) -> f64 {
        match self {
            Unit::Microsecond => 1e-6,
            Unit::Millisecond => 1e-3,
            Unit::Second => 1.,
            Unit::Minute => 60.,
            Unit::Hour => 3600.,
            Unit::Day => 86_400.,
            Unit::Week => 7. * 86_400.,
            Unit::Month => Unit::Year.seconds() / 12.,
            Unit::Year => 365.25 * 86_400.,
        }
    }

    /// What a number with no unit after one of this unit is in.
    fn next_smaller(self) -> Self {
        match self {
            Unit::Microsecond | Unit::Millisecond => Unit::Microsecond,
            Unit::Second => Unit::Millisecond,
            Unit::Minute => Unit::Second,
            Unit::Hour => Unit::Minute,
            Unit::Day => Unit::Hour,
            Unit::Week | Unit::Month => Unit::Day,
            Unit::Year => Unit::Month,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: i64 = NANOSECONDS_PER_SECOND;
    const MS: i64 = 1_000_000;

    #[test]
    fn a_duration_shows_the_units_its_magnitude_needs() {
        let shown = |nanoseconds| format_duration(nanoseconds, Milliseconds::WhenNonZero);
        assert_eq!(shown(41 * S), "41s");
        assert_eq!(shown(13 * 60 * S + 41 * S), "13m 41s");
        assert_eq!(shown(2 * 3600 * S + 3 * 60 * S + 41 * S), "2h 03m 41s");
        assert_eq!(
            shown(86_400 * S + 2 * 3600 * S + 3 * 60 * S + 41 * S),
            "1d 02h 03m 41s"
        );
        assert_eq!(shown(0), "0s");
    }

    #[test]
    fn a_negative_duration_takes_its_units_from_its_magnitude() {
        assert_eq!(
            format_duration(-125 * S, Milliseconds::WhenNonZero),
            "-2m 05s"
        );
    }

    #[test]
    fn milliseconds_show_always_padded_or_only_when_there_are_some() {
        assert_eq!(
            format_duration(13 * 60 * S + 41 * S + 280 * MS, Milliseconds::Always),
            "13m 41s 280ms"
        );
        assert_eq!(format_duration(5 * MS, Milliseconds::Always), "0s 005ms");
        assert_eq!(format_duration(S, Milliseconds::WhenNonZero), "1s");
        assert_eq!(
            format_duration(500 * MS, Milliseconds::WhenNonZero),
            "500ms"
        );
        assert_eq!(
            format_duration(2 * S + 500 * MS, Milliseconds::WhenNonZero),
            "2s 500ms"
        );
    }

    #[test]
    fn each_unit_is_read() {
        for (text, seconds) in [
            ("1ms", 0.001),
            ("1millis", 0.001),
            ("1s", 1.),
            ("1sec", 1.),
            ("1seconds", 1.),
            ("1m", 60.),
            ("1min", 60.),
            ("1minutes", 60.),
            ("1h", 3600.),
            ("1hours", 3600.),
            ("1d", 86_400.),
            ("1w", 604_800.),
            ("1y", 365.25 * 86_400.),
            ("1month", 365.25 * 86_400. / 12.),
            ("1M", 60.),
        ] {
            let parsed = parse_duration(text).unwrap();
            let expected = (seconds * S as f64).round() as i64;
            assert_eq!(parsed, expected, "{text}");
        }
    }

    #[test]
    fn durations_are_summed_with_a_sign_per_number() {
        assert_eq!(parse_duration("3m 2 s").unwrap(), 182 * S);
        assert_eq!(parse_duration("3m-2s").unwrap(), 178 * S);
        assert_eq!(parse_duration("-999m").unwrap(), -999 * 60 * S);
        assert_eq!(parse_duration("-2m 05s").unwrap(), -125 * S);
        assert_eq!(parse_duration("-2m +5s").unwrap(), -115 * S);
        assert_eq!(parse_duration("  999    m   ").unwrap(), 999 * 60 * S);
        assert_eq!(
            parse_duration("4w 8d 13h 47s 318ms").unwrap(),
            (4 * 7 + 8) * 86_400 * S + 13 * 3600 * S + 47 * S + 318 * MS
        );
    }

    #[test]
    fn decimals_are_read() {
        assert_eq!(parse_duration("3.5m").unwrap(), 210 * S);
        assert_eq!(parse_duration("0.25").unwrap(), 250 * MS);
    }

    #[test]
    fn a_number_without_unit_is_in_the_next_smaller_unit() {
        assert_eq!(parse_duration("90").unwrap(), 90 * S);
        assert_eq!(parse_duration("1m 30").unwrap(), 90 * S);
        assert_eq!(parse_duration("2s 500").unwrap(), 2 * S + 500 * MS);
        assert_eq!(parse_duration("1h 5").unwrap(), 3900 * S);
    }

    #[test]
    fn what_is_no_duration_is_refused() {
        assert!(parse_duration("").is_err());
        assert!(parse_duration("   ").is_err());
        assert!(parse_duration("2 fortnights").is_err());
        assert!(parse_duration("m").is_err());
        assert!(parse_duration("1..2s").is_err());
        assert!(parse_duration("abc").is_err());
    }

    #[test]
    fn a_shown_duration_reads_back() {
        for nanoseconds in [
            0,
            41 * S,
            13 * 60 * S + 41 * S + 280 * MS,
            -125 * S,
            90_061 * S,
        ] {
            let shown = format_duration(nanoseconds, Milliseconds::Always);
            assert_eq!(parse_duration(&shown).unwrap(), nanoseconds, "{shown}");
        }
    }
}
