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
use utils::{Error, OptionExt, Result, ResultExt, format_file_size, internal_error, user_error};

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
        let (id, project_omitted_bytes) = match &self.endpoint {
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
            let omitted_note = match project_omitted_bytes {
                Some(bytes) => format!(
                    " Your project was too big to attach ({}): we may ask you for it.",
                    format_file_size(bytes)
                ),
                None => String::new(),
            };
            editor.toasts.notice_with(
                format!(
                    "{what} sent - thank you! Its number is {notice_id}, to ask for it to be deleted.{omitted_note}"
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
fn post(endpoint: &str, report: &Report) -> Result<(String, Option<u64>)> {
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
        "project_zip_base64": null,
        "performance_gzip_base64": report
            .performance_bundle
            .as_ref()
            .map(|bundle| base64(&bundle.gzipped)),
    });
    let project_omitted_bytes = match &report.project_zip {
        Some(project_zip) => {
            // Base64 makes 4 bytes of every 3: known before encoding it, so a
            // project left out is never encoded.
            let encoded_bytes = project_zip.len().div_ceil(3) * 4;
            let bytes = project_zip.len() as u64;
            if serialized_of(&body)?.len() + encoded_bytes > MAX_BODY_BYTES {
                body["project_omitted_bytes"] = bytes.into();
                Some(bytes)
            } else {
                body["project_zip_base64"] = base64(project_zip).into();
                None
            }
        }
        None => None,
    };
    let serialized = serialized_of(&body)?;
    // The process's TLS provider: installed once, ignored when it already is.
    #[expect(
        deprecated,
        reason = "ring has no post-quantum key exchange, which a bug report does not need; aws-lc-rs, which has, builds C with CMake and NASM"
    )]
    let provider = rustls::crypto::ring::default_provider();
    let _ = provider.install_default();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::Rustls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        // Up to 25 MB on a slow connection.
        .timeout_global(Some(Duration::from_secs(300)))
        // A refusal's body says why (`problem` in `feedback.js`), which
        // ureq's error for the status would drop.
        .http_status_as_error(false)
        .build()
        .into();
    let mut response = agent
        .post(endpoint)
        .header("Content-Type", "application/json")
        .send(&serialized[..])
        .map_err(|error| {
            Error::from(error)
                .context("could not send the report")
                .fix("check your internet connection, then send it again")
        })?;
    let status = response.status().as_u16();
    // Read before the status is: a refusal says why in it.
    let answer: Result<serde_json::Value> = response
        .body_mut()
        .read_json()
        .internal_context("the feedback endpoint answered something that is not JSON");
    match status {
        200..=299 => {}
        // The day's cap, which stops a flood of reports from costing us: a
        // real report past it is kept, to send by hand.
        429 => {
            return Err(
                user_error!("too many reports were sent today to take this one")
                    .fix("save it as a .zip and send it by hand, or send it again tomorrow"),
            );
        }
        // The endpoint was reached, and refused: ours to fix, not the user's
        // connection - what the user can get wrong, the dialog refuses first.
        _ => {
            let why = (answer.as_ref().ok())
                .and_then(|answer| answer["error"].as_str())
                .unwrap_or("it gave no reason");
            return Err(internal_error!(
                "the feedback endpoint answered HTTP {status}: {why}"
            ));
        }
    }
    let answer = answer?;
    let id = answer["id"]
        .as_str()
        .map(ToOwned::to_owned)
        .with_internal_context(|| {
            format!("the feedback endpoint answered no report id: {answer}")
        })?;
    Ok((id, project_omitted_bytes))
}

/// The most the endpoint takes: `MAX_BODY_BYTES` in
/// `website/functions/api/feedback.js`, which a change must follow.
const MAX_BODY_BYTES: usize = 25 * 1024 * 1024;

fn serialized_of(body: &serde_json::Value) -> Result<Vec<u8>> {
    serde_json::to_vec(body).internal_context("a report's body does not serialize")
}
