//! Saving a report that could not be sent as a .zip, so nothing the user
//! wrote is lost, and saying where to send it.

#[cfg(test)]
use super::FeedbackKind;
use super::Report;
use super::compress::add_to_zip;
use super::links::{DISCORD, EMAIL};
use crate::editor_state::EditorState;
use crate::toasts::{Lifetime, Link, LinkTarget};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, Tasks, UserCancel,
    Visibility, WhenUnwanted,
};
use utils::{Result, ResultExt};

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
                        target: LinkTarget::Url(format!(
                            "mailto:{EMAIL}?subject=Coollab%20bug%20report"
                        )),
                    },
                    Link {
                        label: "Discord",
                        target: LinkTarget::Url(DISCORD.to_owned()),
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
    let mut add = |name: &str, content: &[u8]| add_to_zip(&mut zip, Path::new(name), content);
    let mut message = format!("kind: {:?}\nversion: {}\n", report.kind, report.version);
    if let Some(email) = &report.email {
        message.push_str(&format!("email: {email}\n"));
    }
    message.push('\n');
    message.push_str(&report.message);
    let written = (|| {
        add("message.txt", message.as_bytes())?;
        if let Some(about) = &report.about {
            add("error.txt", about.as_bytes())?;
        }
        if let Some(log) = &report.log {
            add("log.txt", log.as_bytes())?;
        }
        // As sent: a folder that opens as a project once unzipped.
        if let Some(project_zip) = &report.project_zip {
            add("project.zip", project_zip)?;
        }
        if let Some(bundle) = &report.performance_bundle {
            add("performance.json", bundle.json.as_bytes())?;
        }
        Ok(())
    })();
    written
        .and_then(|()| {
            zip.finish()
                .map(|_| ())
                .context("could not finish the .zip")
        })
        .with_context(|| format!("could not write '{}'", path.display()))
        .map_err(|error| error.fix("choose another folder"))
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
        project_zip: None,
        performance_bundle: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::performance_report::PerformanceBundle;

    #[test]
    fn an_unsent_report_saves_as_a_zip_of_its_parts() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("report.zip");
        let mut report = report_for_test(Some("the log".to_owned()));
        report.performance_bundle = Some(Arc::new(PerformanceBundle {
            recording_started_at: "2026-11-15 10:00:00.000".to_owned(),
            json: "{}".to_owned(),
            gzipped: Vec::new(),
        }));
        write_zip(&report, &path).unwrap();
        let mut archive = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        let mut names: Vec<String> = archive
            .file_names()
            .map(|name| name.unwrap().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["log.txt", "message.txt", "performance.json"]);
        let mut log = String::new();
        std::io::Read::read_to_string(&mut archive.by_name("log.txt").unwrap(), &mut log).unwrap();
        assert_eq!(log, "the log");
    }
}
