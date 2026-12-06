use super::{log_session, require_log};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::logging::{entry_level, parts_of};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use std::path::PathBuf;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use tracing::Level;
use utils::{Result, ResultExt, user_error};

/// The session's log: the last lines, filtered, or the whole file with
/// `full`. The answer names the file too, so a local agent can read all of
/// it with its own tools. Every command, task, error and warning of the
/// session is in there, after a header saying what build runs on what
/// machine; `log.verbose` adds the packages' diagnostics.
#[derive(Deserialize, JsonSchema)]
pub struct Read {
    /// How many entries from the end, after the filters below - an entry
    /// being a line, with the indented lines that continue it. Default 200.
    #[serde(default = "default_last_entries")]
    pub last_entries: usize,
    /// Only entries at this level or above: `trace`, `debug`, `info`,
    /// `warn` or `error`.
    #[serde(default)]
    pub min_level: Option<String>,
    /// Only entries containing this text.
    #[serde(default)]
    pub contains: Option<String>,
    /// The whole file, however long: a verbose session's log can be
    /// megabytes, which is why the default is a tail.
    #[serde(default)]
    pub full: bool,
}

fn default_last_entries() -> usize {
    200
}

impl Command for Read {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let log = log_session(ctx)?;
        #[expect(
            clippy::map_err_ignore,
            reason = "tracing's error says only that the text is no level, which ours says with the levels"
        )]
        let min_level = self
            .min_level
            .as_deref()
            .map(|text| {
                text.parse::<Level>().map_err(|_| {
                    user_error!("'{text}' is not a log level")
                        .fix("use trace, debug, info, warn or error")
                })
            })
            .transpose()?;
        let handle = ctx.tasks.spawn(ReadLog {
            first_part: log.file.clone(),
            filter: Filter {
                last_entries: (!self.full).then_some(self.last_entries),
                min_level,
                contains: self.contains,
            },
        })?;
        Ok(CommandCompletion::Pending(handle))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_log(ctx)
    }

    fn display_name(&self) -> String {
        "Read the log".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Read {
    const RISK: Risk = Risk::ReadOnly;
}

#[derive(Debug)]
struct Filter {
    /// `None` for the whole file.
    last_entries: Option<usize>,
    min_level: Option<Level>,
    contains: Option<String>,
}

/// Reads the file off the UI thread: a log can be large, and a disk slow.
#[derive(Debug)]
struct ReadLog {
    first_part: PathBuf,
    filter: Filter,
}

impl Task for ReadLog {
    type Output = CommandOutput;

    fn name(&self) -> String {
        "Read the log".to_owned()
    }

    fn family(&self) -> Family {
        Family::Awaited
    }

    fn lane(&self) -> Lane {
        Lane::Blocking
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Cancel
    }

    fn visibility(&self) -> Visibility {
        Visibility::Invisible
    }

    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Allowed
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, _task: TaskContext) -> Result<CommandOutput> {
        let mut text = String::new();
        for part in parts_of(&self.first_part) {
            text.push_str(
                &std::fs::read_to_string(&part)
                    .with_context(|| format!("could not read the log '{}'", part.display()))?,
            );
        }
        let entries = entries(&text);
        let total = entries.len();
        let kept: Vec<&Entry> = entries
            .iter()
            // `tracing` orders levels by verbosity: `TRACE` is the greatest.
            .filter(|entry| self.filter.min_level.is_none_or(|min| entry.level <= min))
            .filter(|entry| {
                self.filter
                    .contains
                    .as_deref()
                    .is_none_or(|needle| entry.text.contains(needle))
            })
            .collect();
        let skipped = self
            .filter
            .last_entries
            .map_or(0, |last| kept.len().saturating_sub(last));
        let text: Vec<&str> = kept[skipped..].iter().map(|entry| entry.text).collect();
        Ok(CommandOutput::Json(json!({
            "path": self.first_part.display().to_string(),
            "entries_in_file": total,
            "entries_matching": kept.len(),
            "text": text.join("\n"),
        })))
    }
}

/// One log entry: a line that starts with a timestamp and a level, plus the
/// continuation lines of a multi-line message (the header, a panic).
struct Entry<'a> {
    level: Level,
    text: &'a str,
}

fn entries(text: &str) -> Vec<Entry<'_>> {
    let mut entries: Vec<(Level, std::ops::Range<usize>)> = Vec::new();
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        if let Some(level) = entry_level(line) {
            entries.push((level, offset..offset));
        }
        // A line before the first entry (there is none in practice) is dropped.
        if let Some((_, range)) = entries.last_mut() {
            range.end = offset + line.len();
        }
        offset += line.len();
    }
    entries
        .into_iter()
        .map(|(level, range)| Entry {
            level,
            text: text[range].trim_end_matches('\n'),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_multi_line_message_is_one_entry_at_its_level() {
        let text = r"2026-10-11 14:03:22.418 INFO  [system] Coollab 2.0
    os: Windows
2026-10-11 14:03:23.000 WARN  [editor] careful
2026-10-11 14:03:24.000 ERROR [editor] boom
";
        let entries = entries(text);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].level, Level::INFO);
        assert!(entries[0].text.contains("os: Windows"));
        assert_eq!(entries[1].level, Level::WARN);
        assert_eq!(entries[2].level, Level::ERROR);
        assert_eq!(
            entries[2].text,
            "2026-10-11 14:03:24.000 ERROR [editor] boom"
        );
    }
}
