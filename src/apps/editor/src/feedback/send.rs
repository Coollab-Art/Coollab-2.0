//! Posting a report to the website's endpoint. When that fails, the error
//! carries the report, so the UI can offer to save it (`save_unsent.rs`).

use super::compress::{MAX_COMPRESSED_LOG_BYTES, base64, gzip_log};
use super::{FeedbackKind, Report, ReportParts};
use crate::command::CommandOutput;
use crate::editor_state::EditorState;
use crate::toasts::Lifetime;
use std::sync::Arc;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::{Error, OptionExt, Result, ResultExt, internal_error, user_error};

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
        let (id, project_omitted) = match &self.endpoint {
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
            let omitted = match project_omitted {
                Some(bytes) => format!(
                    " Your project was too big to attach ({:.0} MB): we may ask you for it.",
                    bytes as f64 / 1024.0 / 1024.0
                ),
                None => String::new(),
            };
            editor.toasts.notice_with(
                format!(
                    "{what} sent - thank you! Its number is {notice_id}, to ask for it to be deleted.{omitted}"
                ),
                Vec::new(),
                Lifetime::UntilClosed,
            );
        })
        .await?;
        Ok(CommandOutput::Json(serde_json::json!({ "id": id })))
    }
}

/// Posts the report as one JSON body, the log gzipped and the project
/// zipped - left out when the body would pass the endpoint's limit, its size
/// said instead. Returns the report's id, which the endpoint answers with,
/// and the size of the project left out, if it was.
fn post(endpoint: &str, report: &Report) -> Result<(String, Option<usize>)> {
    let mut body = serde_json::json!({
        "kind": report.kind,
        "message": report.message,
        "email": report.email,
        "version": report.version,
        "about": report.about,
        "log_gzip_base64": report
            .log
            .as_deref()
            .map(|log| gzip_log(log, MAX_COMPRESSED_LOG_BYTES))
            .transpose()?,
        "project_zip_base64": report.project_zip.as_deref().map(base64),
        "performance_gzip_base64": report
            .performance_bundle
            .as_ref()
            .map(|bundle| base64(&bundle.gzipped)),
    });
    let project_omitted = match (&report.project_zip, body_bytes(&body)? > MAX_BODY_BYTES) {
        (Some(project_zip), true) => {
            body["project_zip_base64"] = serde_json::Value::Null;
            body["project_omitted_bytes"] = project_zip.len().into();
            Some(project_zip.len())
        }
        (Some(_), false) | (None, _) => None,
    };
    // The process's TLS provider: installed once, ignored when it already is.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::Rustls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        // Up to 25 MB on a slow connection.
        .timeout_global(Some(Duration::from_secs(300)))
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
    let id = answer["id"]
        .as_str()
        .map(ToOwned::to_owned)
        .with_internal_context(|| {
            format!("the feedback endpoint answered no report id: {answer}")
        })?;
    Ok((id, project_omitted))
}

/// The most the endpoint takes (`website/functions/api/feedback.js`).
const MAX_BODY_BYTES: usize = 25 * 1024 * 1024;

fn body_bytes(body: &serde_json::Value) -> Result<usize> {
    Ok(serde_json::to_vec(body)
        .internal_context("a report's body does not serialize")?
        .len())
}
