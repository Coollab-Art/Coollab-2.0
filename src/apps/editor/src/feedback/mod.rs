//! What a user or an agent sends us: a bug report, or feedback (an idea,
//! something they don't like). One draft for every way in - the dialog, an
//! internal error's toast, the crash prompt, an agent's `feedback.send` -
//! assembled into one report and posted to the website's endpoint, or saved
//! as a .zip to send by hand when that fails. What a report holds and why:
//! `204-Error Reporting.md`.

mod about;
mod compress;
mod dialog;
pub mod links;
mod report_project;
mod save_unsent;
mod send;

pub use about::{About, show_about_window};
pub use compress::gzip;
use compress::zipped_project;
pub use dialog::{FeedbackDialog, show_feedback_dialog};
pub use report_project::ProjectToSend;
pub use save_unsent::spawn_save_unsent;
pub use send::{SendReport, UnsentReport};

/// The windows the Help menu and the feedback button open, and where a
/// report goes.
#[derive(Default)]
pub struct Feedback {
    pub dialog: FeedbackDialog,
    pub about: About,
    /// `None` sends nothing: a test editor, which must never reach the
    /// internet. A report then fails as unsent, and can be saved.
    pub endpoint: Option<String>,
    /// The last performance report recorded, which a bug report can carry.
    pub performance_bundle: Option<Arc<PerformanceBundle>>,
}

use crate::performance_report::PerformanceBundle;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, Deserialize, JsonSchema, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FeedbackKind {
    /// Something that does not work: sent with the session's log, which
    /// holds the system info, and the project unless left out.
    #[default]
    Bug,
    /// An idea, or something the user doesn't like: the message and the
    /// version only.
    Feedback,
}

/// What the user writes, and what they choose to send with it.
#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
pub struct Draft {
    #[serde(default)]
    pub kind: FeedbackKind,
    #[serde(default)]
    pub message: String,
    /// Where to write about this report - a question, or that it is fixed -
    /// if the user wants that. Only used for it.
    #[serde(default)]
    pub email: String,
    /// Sends the project - its graphs and tables, no image or video, only
    /// their paths - with a bug report: a report without it is often
    /// impossible to reproduce.
    #[serde(default = "attach_project_by_default")]
    pub attach_project: bool,
    /// The error the report is about, its details, when it comes from one,
    /// or the crash the crash prompt reports.
    #[serde(default)]
    pub about: Option<String>,
    /// Sends the log of the session that crashed instead of this one's.
    #[serde(default)]
    pub crashed_session: bool,
    /// With a bug report, sends the last performance report recorded.
    #[serde(default)]
    pub attach_performance: bool,
}

fn attach_project_by_default() -> bool {
    true
}

impl Draft {
    /// The email to send, trimmed; `None` when the user left it empty.
    pub fn email(&self) -> Option<&str> {
        Some(self.email.trim()).filter(|email| !email.is_empty())
    }

    /// Why the endpoint would refuse the report, or there is nothing to
    /// send: the endpoint refuses it whole, so the dialog and the command
    /// refuse it first. `None` when it can be sent.
    pub fn refusal(&self) -> Option<&'static str> {
        if self.message.trim().is_empty() && self.about.is_none() {
            return Some("the message is empty: say what happened, or what you would like");
        }
        if js_length(&self.message) > MAX_MESSAGE_CHARS {
            return Some("the message is too long: shorten it");
        }
        if !self.email().is_none_or(is_email_address) {
            return Some("the email is not an email address: fix it, or leave it empty");
        }
        None
    }
}

/// The endpoint's limits (`website/functions/api/feedback.js`), the same
/// numbers: `scripts/check_feedback_limits.py` checks it.
const MAX_MESSAGE_CHARS: usize = 20_000;
const MAX_EMAIL_CHARS: usize = 320;

/// The length the endpoint measures, JavaScript's: in UTF-16 code units.
fn js_length(text: &str) -> usize {
    text.encode_utf16().count()
}

/// The endpoint's own test of an email address (`validate` in
/// `website/functions/api/feedback.js`): at most `MAX_EMAIL_CHARS`,
/// something on each side of a single `@`, and no whitespace.
fn is_email_address(text: &str) -> bool {
    let Some((local, domain)) = text.split_once('@') else {
        return false;
    };
    let is_part = |part: &str| !part.is_empty() && !part.contains(char::is_whitespace);
    js_length(text) <= MAX_EMAIL_CHARS && is_part(local) && is_part(domain) && !domain.contains('@')
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            kind: FeedbackKind::default(),
            message: String::new(),
            email: String::new(),
            attach_project: attach_project_by_default(),
            about: None,
            crashed_session: false,
            attach_performance: false,
        }
    }
}

/// What is sent, assembled: what `feedback.preview` shows, and what the
/// endpoint receives.
#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub kind: FeedbackKind,
    pub message: String,
    pub email: Option<String>,
    /// `2.0.0-alpha.1 (32d4f17c)`: when it is already fixed or added.
    pub version: String,
    /// The error the report is about, when it comes from one, its home folder
    /// written `~`.
    pub about: Option<String>,
    /// A bug's session log, header (the system info) included.
    pub log: Option<String>,
    /// A bug's project, if the user sent it: its folder, zipped. Sent as its
    /// own field and saved as its own file: never in the report's JSON.
    #[serde(skip)]
    pub project_zip: Option<Vec<u8>>,
    /// A bug's performance report, if the user sent it. Sent as its own
    /// gzipped field and saved as its own file: never in the report's JSON.
    #[serde(skip)]
    pub performance_bundle: Option<Arc<PerformanceBundle>>,
}

/// What a report is assembled from: what the UI thread knows, the log read
/// and the project redacted off it.
#[derive(Clone, Debug)]
pub struct ReportParts {
    pub draft: Draft,
    pub project: Option<ProjectToSend>,
    /// The first part of the log to send, `None` for feedback or without a
    /// log file.
    pub log: Option<PathBuf>,
    /// The last performance report recorded, if any.
    pub performance_bundle: Option<Arc<PerformanceBundle>>,
}

impl ReportParts {
    /// Reads the log and redacts the project: slow, off the UI thread.
    pub fn assemble(self) -> utils::Result<Report> {
        let Self {
            draft,
            project,
            log,
            performance_bundle,
        } = self;
        let log = match (draft.kind, log) {
            (FeedbackKind::Bug, Some(first_part)) => Some(read_log(&first_part)?),
            (FeedbackKind::Bug, None) | (FeedbackKind::Feedback, _) => None,
        };
        let email = draft.email().map(ToOwned::to_owned);
        Ok(Report {
            kind: draft.kind,
            message: draft.message,
            email,
            version: version(),
            // An error's paths name the user, as the log's would.
            about: draft.about.as_deref().map(crate::logging::redact_home),
            log,
            project_zip: match draft.kind {
                FeedbackKind::Bug if draft.attach_project => project
                    .map(|project| zipped_project(&project.into_files()?))
                    .transpose()?,
                FeedbackKind::Bug | FeedbackKind::Feedback => None,
            },
            performance_bundle: match draft.kind {
                FeedbackKind::Bug if draft.attach_performance => performance_bundle,
                FeedbackKind::Bug | FeedbackKind::Feedback => None,
            },
        })
    }
}

/// The version and commit of this build.
pub fn version() -> String {
    format!(
        "{} ({})",
        env!("CARGO_PKG_VERSION"),
        env!("COOLLAB_GIT_COMMIT")
    )
}

/// Every part of the session's log, in order.
fn read_log(first_part: &std::path::Path) -> utils::Result<String> {
    use utils::ResultExt;
    let mut text = String::new();
    for part in crate::logging::parts_of(first_part) {
        let bytes = std::fs::read(&part)
            .with_context(|| format!("could not read the log '{}'", part.display()))?;
        text.push_str(&String::from_utf8_lossy(&bytes));
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A session of two parts, and another session's file next to it.
    fn log_folder() -> (tempfile::TempDir, PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let first = folder.path().join("coollab-2026-10-11_14-03-22_p12.log");
        std::fs::write(&first, "the header\n").unwrap();
        std::fs::write(
            folder
                .path()
                .join("coollab-2026-10-11_14-03-22_p12.part3.log"),
            "the end\n",
        )
        .unwrap();
        std::fs::write(
            folder.path().join("coollab-2026-10-10_09-00-00_p7.log"),
            "another session\n",
        )
        .unwrap();
        (folder, first)
    }

    fn assemble(kind: FeedbackKind, log: PathBuf) -> Report {
        ReportParts {
            draft: Draft {
                kind,
                attach_project: true,
                ..Draft::default()
            },
            project: Some(
                ProjectToSend::of_loro(&loro::LoroDoc::new(), Default::default()).unwrap(),
            ),
            log: Some(log),
            performance_bundle: None,
        }
        .assemble()
        .unwrap()
    }

    #[test]
    fn an_email_is_checked_as_the_endpoint_checks_it() {
        for valid in ["a@b", "jane.doe@example.org"] {
            assert!(is_email_address(valid), "{valid}");
        }
        let too_long = format!("a@{}", "b".repeat(MAX_EMAIL_CHARS));
        for invalid in ["Jane", "a @b", "a@", "@b", "a@b@c", "a@b c", &too_long] {
            assert!(!is_email_address(invalid), "{invalid}");
        }
    }

    /// Counted as the endpoint counts it, in UTF-16 code units: an emoji is
    /// two.
    #[test]
    fn a_message_over_the_endpoint_s_limit_is_refused() {
        let draft = |message: String| Draft {
            message,
            ..Draft::default()
        };
        assert!(draft("a".repeat(MAX_MESSAGE_CHARS)).refusal().is_none());
        assert!(
            draft("😀".repeat(MAX_MESSAGE_CHARS / 2 + 1))
                .refusal()
                .is_some()
        );
    }

    #[test]
    fn a_bug_report_carries_every_part_of_its_session_s_log_and_the_project() {
        let (_folder, first) = log_folder();
        let report = assemble(FeedbackKind::Bug, first);
        let log = report.log.unwrap();
        assert!(
            log.contains("the header") && log.contains("the end"),
            "{log}"
        );
        assert!(!log.contains("another session"), "{log}");
        assert!(report.project_zip.is_some());
    }

    #[test]
    fn the_error_a_report_is_about_reads_the_home_folder_as_a_tilde() {
        let home = dirs::home_dir().unwrap();
        let report = ReportParts {
            draft: Draft {
                about: Some(format!("could not read '{}'", home.join("a.png").display())),
                ..Draft::default()
            },
            project: None,
            log: None,
            performance_bundle: None,
        }
        .assemble()
        .unwrap();
        let about = report.about.unwrap();
        assert!(!about.contains(&*home.to_string_lossy()), "{about}");
        assert!(about.contains("~"), "{about}");
    }

    #[test]
    fn feedback_carries_neither_log_nor_project() {
        let (_folder, first) = log_folder();
        let report = assemble(FeedbackKind::Feedback, first);
        assert!(report.log.is_none());
        assert!(report.project_zip.is_none());
    }
}
