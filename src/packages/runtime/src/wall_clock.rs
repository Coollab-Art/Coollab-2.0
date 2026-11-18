use chrono::{Datelike, Timelike};
use slots::prelude::{DateValue, glam};

/// The wall clock's local date, as a driver gives the current date to a
/// scene reading it: unaffected by time's speed and pause.
pub fn wall_clock_date() -> DateValue {
    let now = chrono::Local::now();
    let seconds_in_day =
        now.num_seconds_from_midnight() as f64 + now.nanosecond() as f64 / 1_000_000_000.0;
    DateValue(glam::DVec4::new(
        now.year() as f64,
        now.month() as f64,
        now.day() as f64,
        seconds_in_day,
    ))
}
