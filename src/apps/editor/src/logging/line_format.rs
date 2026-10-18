//! How one entry reads, in the file and the console alike:
//!
//! `2026-10-11 14:03:22.418 WARN  [error] status Compile: the nodes form a cycle`
//!
//! A short tag instead of a module path (`coollab::` dropped from ours, the
//! crate name for a third party's), the local time without its UTC offset
//! (the header states the time zone once), and the lines of a multi-line
//! message indented under it, so an entry always starts at a timestamp.

use std::fmt::Write as _;
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::{FmtContext, FormatEvent, FormatFields};
use tracing_subscriber::registry::LookupSpan;

/// What a continuation line starts with.
const CONTINUATION: &str = "    ";

pub struct LineFormat;

impl<S, N> FormatEvent<S, N> for LineFormat
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &FmtContext<'_, S, N>,
        mut writer: Writer<'_>,
        event: &Event<'_>,
    ) -> std::fmt::Result {
        let metadata = event.metadata();
        let mut message = String::new();
        // The spans an event happens in (`#[instrument]` in the runtime),
        // outermost first.
        if let Some(scope) = ctx.event_scope() {
            let spans: Vec<&str> = scope.from_root().map(|span| span.name()).collect();
            if !spans.is_empty() {
                let _ = write!(message, "{}: ", spans.join(":"));
            }
        }
        ctx.format_fields(Writer::new(&mut message), event)?;

        let (color, reset) = if writer.has_ansi_escapes() {
            (level_color(*metadata.level()), "\x1b[0m")
        } else {
            ("", "")
        };
        write!(
            writer,
            "{} {color}{:<5}{reset} [{}] ",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f"),
            metadata.level(),
            tag(metadata.target()),
        )?;
        let mut lines = message.trim_end().lines();
        writeln!(writer, "{}", lines.next().unwrap_or_default())?;
        for line in lines {
            writeln!(writer, "{CONTINUATION}{line}")?;
        }
        Ok(())
    }
}

/// `coollab::command` reads `command`; anyone else's target, its crate:
/// `wgpu_core::device::resource` reads `wgpu_core`.
fn tag(target: &str) -> &str {
    match target.strip_prefix("coollab::") {
        Some(ours) => ours,
        None => target.split("::").next().unwrap_or(target),
    }
}

fn level_color(level: Level) -> &'static str {
    match level {
        Level::ERROR => "\x1b[31m",
        Level::WARN => "\x1b[33m",
        Level::INFO => "\x1b[32m",
        Level::DEBUG => "\x1b[34m",
        Level::TRACE => "\x1b[35m",
    }
}

/// The level of a line that starts an entry, `None` for a line that
/// continues one: the inverse of [`LineFormat`], which `log.read` splits the
/// file into entries with. Continuation lines are indented, so a
/// backtrace's "   3: std::rt" or a header's figures never start one.
pub fn entry_level(line: &str) -> Option<Level> {
    if line.starts_with(CONTINUATION)
        || !line.starts_with(|character: char| character.is_ascii_digit())
    {
        return None;
    }
    let mut words = line.split(' ').filter(|word| !word.is_empty());
    let _date = words.next()?;
    let _time = words.next()?;
    // By name only: `Level` also parses "1" to "5".
    match words.next()? {
        "TRACE" => Some(Level::TRACE),
        "DEBUG" => Some(Level::DEBUG),
        "INFO" => Some(Level::INFO),
        "WARN" => Some(Level::WARN),
        "ERROR" => Some(Level::ERROR),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logging::test_support::logged;

    #[test]
    fn an_entry_starts_at_a_timestamp_and_its_other_lines_are_indented() {
        let text = logged(|| tracing::warn!(target: "coollab::error", "first\nsecond"));
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("WARN"));
        assert!(lines[0].contains("[error] first"));
        assert_eq!(lines[1], "    second");
    }

    /// What is written reads back: the first line at its level, the others
    /// as its continuation, whatever they look like.
    #[test]
    fn an_entry_reads_back_at_its_level() {
        let text = logged(|| {
            tracing::error!(target: "coollab::panic", "boom\n1 2 3\n   3: std::rt::lang_start");
            tracing::info!("next");
        });
        let levels: Vec<Option<Level>> = text.lines().map(entry_level).collect();
        assert_eq!(levels, [Some(Level::ERROR), None, None, Some(Level::INFO)]);
    }

    #[test]
    fn a_tag_is_short() {
        assert_eq!(tag("coollab::command"), "command");
        assert_eq!(tag("wgpu_core::device::resource"), "wgpu_core");
        assert_eq!(tag("editor"), "editor");
    }
}
