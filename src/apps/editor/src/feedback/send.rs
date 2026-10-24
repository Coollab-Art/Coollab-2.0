//! Posting a report to the website's endpoint, and saving it as a .zip when
//! that fails, so nothing the user wrote is lost.

use super::links::{DISCORD, EMAIL};
use super::{FeedbackKind, Report, ReportParts};
use crate::command::CommandOutput;
use crate::editor_state::EditorState;
use crate::toasts::{Lifetime, Link};
use base64::Engine;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, Tasks, UserCancel,
    Visibility, WhenUnwanted,
};
use utils::{Error, Result, ResultExt, internal_error, user_error};

/// The most a report's compressed log may weigh: the endpoint takes 5 MB in
/// all, and base64 adds a third.
const LOG_BYTES_SENT: usize = 3 * 1024 * 1024;
/// A log over this, uncompressed, keeps its beginning (the header, the
/// startup) and its end, the middle cut. Text compresses about tenfold.
const LOG_BYTES_KEPT: usize = 24 * 1024 * 1024;
const LOG_HEAD_BYTES: usize = 2 * 1024 * 1024;

/// Attached to a report that could not be sent, so the UI can offer to save
/// it instead.
#[derive(Debug)]
pub struct UnsentReport(pub Arc<Report>);

/// Assembles a report and posts it. The user just asked for it, so it shows
/// a progress bar and the app waits for it before quitting.
#[derive(Debug)]
pub struct SendReport {
    pub parts: ReportParts,
    /// Where to post it; `None` sends nothing.
    pub endpoint: Option<String>,
}

impl Task for SendReport {
    type Output = CommandOutput;

    fn name(&self) -> String {
        match self.parts.draft.kind {
            FeedbackKind::Bug => "Send the bug report".to_owned(),
            FeedbackKind::Feedback => "Send the feedback".to_owned(),
        }
    }

    fn family(&self) -> Family {
        Family::Visible
    }

    fn lane(&self) -> Lane {
        Lane::Blocking
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    /// Sent whether or not anyone waits for the answer.
    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Continue
    }

    fn visibility(&self) -> Visibility {
        Visibility::ProgressBar
    }

    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    /// What the user wrote is not thrown away by closing the window.
    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Finish
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Allowed
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<CommandOutput> {
        let crashed_session = self.parts.draft.crashed_session;
        let crash_log = self.parts.log.clone();
        let report = Arc::new(self.parts.assemble()?);
        let id = match &self.endpoint {
            Some(endpoint) => post(endpoint, &report),
            None => Err(user_error!("this editor sends no report")
                .fix("save it as a .zip and send it by hand")),
        }
        .map_err(|error| error.attach(UnsentReport(report.clone())))?;
        if crashed_session && let Some(log) = crash_log.as_ref().and_then(|log| log.parent()) {
            crate::logging::answer_crash(log);
        }
        let kind = report.kind;
        let notice_id = id.clone();
        task.main(move |editor: &mut EditorState| {
            // Until closed: the number is there to be copied.
            let what = match kind {
                FeedbackKind::Bug => "Bug report",
                FeedbackKind::Feedback => "Feedback",
            };
            editor.toasts.notice_with(
                format!(
                    "{what} sent - thank you! Its number is {notice_id}, to ask for it to be deleted."
                ),
                Vec::new(),
                Lifetime::UntilClosed,
            );
        })
        .await?;
        Ok(CommandOutput::Json(serde_json::json!({ "id": id })))
    }
}

/// Posts the report as one JSON body, the log gzipped. Returns the report's
/// id, which the endpoint answers with.
fn post(endpoint: &str, report: &Report) -> Result<String> {
    let body = serde_json::json!({
        "kind": report.kind,
        "message": report.message,
        "email": report.email,
        "version": report.version,
        "about": report.about,
        "log_gzip_base64": report.log.as_deref().map(gzip_log).transpose()?,
        "project": report.project,
    });
    // The process's TLS provider: installed once, ignored when it already is.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::Rustls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .timeout_global(Some(Duration::from_secs(60)))
        .build()
        .into();
    let mut response = agent
        .post(endpoint)
        .send_json(&body)
        .map_err(|error| match error {
            // The day's cap, which stops a flood of reports from costing us:
            // a real report past it is kept, to send by hand.
            ureq::Error::StatusCode(429) => {
                user_error!("too many reports were sent today to take this one")
                    .fix("save it as a .zip and send it by hand, or send it again tomorrow")
            }
            // The endpoint was reached, and refused: ours to fix, not the user's
            // connection.
            ureq::Error::StatusCode(status) => {
                internal_error!("the feedback endpoint answered HTTP {status}")
            }
            error => Error::from(error)
                .context("could not send the report")
                .fix("check your internet connection, then send it again"),
        })?;
    let answer: serde_json::Value = response
        .body_mut()
        .read_json()
        .internal_context("the feedback endpoint answered something that is not JSON")?;
    answer["id"]
        .as_str()
        .map(ToOwned::to_owned)
        .ok_or_else(|| internal_error!("the feedback endpoint answered no report id: {answer}"))
}

/// The log, gzipped then base64'd, cut to fit the endpoint: its beginning
/// and its end are kept, the middle of a days-long session goes.
fn gzip_log(log: &str) -> Result<String> {
    let mut kept = cut_middle(log, LOG_BYTES_KEPT);
    let mut compressed = gzip(&kept)?;
    if compressed.len() > LOG_BYTES_SENT {
        let ratio = compressed.len() / kept.len().max(1) + 1;
        kept = cut_middle(&kept, LOG_BYTES_SENT / ratio.max(1));
        compressed = gzip(&kept)?;
    }
    Ok(base64::engine::general_purpose::STANDARD.encode(compressed))
}

fn gzip(text: &str) -> Result<Vec<u8>> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder
        .write_all(text.as_bytes())
        .internal_context("could not compress the log")?;
    encoder
        .finish()
        .internal_context("could not compress the log")
}

/// `text` if it is at most `max_bytes`, else its first `LOG_HEAD_BYTES` (or
/// a third, for a small `max_bytes`) and its end, with a line saying what
/// was cut. Cuts fall on line ends.
fn cut_middle(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let head_bytes = LOG_HEAD_BYTES.min(max_bytes / 3);
    let tail_bytes = max_bytes - head_bytes;
    let head_end = line_end_before(text, head_bytes);
    let tail_start = line_end_before(text, text.len() - tail_bytes);
    let cut_lines = text[head_end..tail_start].lines().count();
    format!(
        // `head_end` is a line start: the marker gets a line of its own.
        "{}[... {cut_lines} lines cut to fit the report ...]\n{}",
        &text[..head_end],
        &text[tail_start..]
    )
}

/// The end of the last whole line before `index`, or 0.
fn line_end_before(text: &str, index: usize) -> usize {
    let index = (0..=index.min(text.len()))
        .rev()
        .find(|index| text.is_char_boundary(*index))
        .unwrap_or(0);
    text[..index].rfind('\n').map_or(0, |newline| newline + 1)
}

/// Asks where to save an unsent report, then writes it there as a .zip and
/// says where to send it. On the Main lane, as the export dialog's file
/// picker is, for the same reason (`image_export_dialog/pick_path.rs`).
pub fn spawn_save_unsent(tasks: &Tasks, report: Arc<Report>) -> Result<()> {
    let dialog = rfd::AsyncFileDialog::new()
        .add_filter("Zip", &["zip"])
        .set_file_name("coollab-report.zip")
        .save_file();
    tasks.spawn(SaveUnsentReport {
        report,
        dialog: Box::pin(dialog),
    })?;
    Ok(())
}

struct SaveUnsentReport {
    report: Arc<Report>,
    dialog: std::pin::Pin<Box<dyn Future<Output = Option<rfd::FileHandle>> + Send>>,
}

impl std::fmt::Debug for SaveUnsentReport {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("SaveUnsentReport")
    }
}

impl Task for SaveUnsentReport {
    type Output = ();

    fn name(&self) -> String {
        "Save the report".to_owned()
    }

    fn family(&self) -> Family {
        Family::Awaited
    }

    fn lane(&self) -> Lane {
        Lane::Main
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Continue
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

    async fn run(self, task: TaskContext) -> Result<()> {
        let Some(file) = self.dialog.await else {
            return Ok(());
        };
        let path = file.path().to_owned();
        let report = self.report;
        let saved = path.clone();
        task.blocking(move || write_zip(&report, &saved)).await??;
        task.main(move |editor: &mut EditorState| {
            editor.toasts.notice_with(
                format!(
                    "Report saved as {}. Send it to us by email or on Discord.",
                    path.display()
                ),
                vec![
                    Link {
                        label: "Email us",
                        url: format!("mailto:{EMAIL}?subject=Coollab%20bug%20report"),
                    },
                    Link {
                        label: "Discord",
                        url: DISCORD.to_owned(),
                    },
                ],
                Lifetime::UntilClosed,
            );
        })
        .await
    }
}

/// The report as a .zip a person can open: one file per part.
fn write_zip(report: &Report, path: &PathBuf) -> Result<()> {
    let file = std::fs::File::create(path)
        .with_context(|| format!("could not create '{}'", path.display()))
        .map_err(|error| error.fix("choose another folder"))?;
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default();
    let mut add = |name: &str, content: &[u8]| -> Result<()> {
        zip.start_file(name, options)
            .internal_context("could not add a file to the report's .zip")?;
        zip.write_all(content)
            .with_context(|| format!("could not write '{}'", path.display()))
    };
    let mut message = format!("kind: {:?}\nversion: {}\n", report.kind, report.version);
    if let Some(email) = &report.email {
        message.push_str(&format!("email: {email}\n"));
    }
    message.push('\n');
    message.push_str(&report.message);
    add("message.txt", message.as_bytes())?;
    if let Some(about) = &report.about {
        add("error.txt", about.as_bytes())?;
    }
    if let Some(log) = &report.log {
        add("log.txt", log.as_bytes())?;
    }
    if let Some(project) = &report.project {
        let json = serde_json::to_string_pretty(project)
            .internal_context("the project does not serialize")?;
        add("project.json", json.as_bytes())?;
    }
    zip.finish()
        .with_context(|| format!("could not write '{}'", path.display()))?;
    Ok(())
}

/// A report a test can build without a session.
#[cfg(test)]
pub fn report_for_test(log: Option<String>) -> Report {
    Report {
        kind: FeedbackKind::Bug,
        message: "it broke".to_owned(),
        email: None,
        version: super::version(),
        about: None,
        log,
        project: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_log_keeps_its_beginning_and_its_end() {
        let lines: String = (0..10_000).map(|line| format!("line {line}\n")).collect();
        let cut = cut_middle(&lines, 4_000);
        assert!(cut.len() <= 4_000 + 100, "{}", cut.len());
        assert!(cut.starts_with("line 0\n"));
        assert!(cut.ends_with("line 9999\n"));
        assert!(cut.contains("lines cut"));
        // Whole lines on both sides of the cut.
        assert!(
            cut.lines()
                .all(|line| line.starts_with("line ") || line.contains("cut"))
        );
    }

    #[test]
    fn a_short_log_is_sent_whole() {
        assert_eq!(cut_middle("a\nb\n", 100), "a\nb\n");
    }

    #[test]
    fn an_unsent_report_saves_as_a_zip_of_its_parts() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("report.zip");
        write_zip(&report_for_test(Some("the log".to_owned())), &path).unwrap();
        let mut archive = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        let mut names: Vec<String> = archive
            .file_names()
            .map(|name| name.unwrap().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["log.txt", "message.txt"]);
        let mut log = String::new();
        std::io::Read::read_to_string(&mut archive.by_name("log.txt").unwrap(), &mut log).unwrap();
        assert_eq!(log, "the log");
    }
}
