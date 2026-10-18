use super::all_options;
use crate::editor_state::EditorState;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tasks::{
    Coalesce, Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, Tasks,
    Trigger, UserCancel, Visibility, WhenUnwanted,
};
use utils::{DebugOption, Result};
use utils::{Error, ResultExt};

/// Switches on the options the file saved in `user_data_directory` names.
/// Returns the ids it names that no option has any more, for the caller to
/// warn about.
pub fn load_options(user_data_directory: &Path) -> Result<Vec<String>> {
    let path = options_file(user_data_directory);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(Error::from(error)
                .context(format!(
                    "could not read the debug options from {}",
                    path.display()
                ))
                .fix("check the file is readable, or delete it"));
        }
    };
    let options: Vec<&'static DebugOption> = all_options().collect();
    apply_json(&text, &options)
        .with_context(|| format!("{} is not a debug options file", path.display()))
        .fix("fix it, or delete it to start from no debug option")
}

/// What saves the debug options, on the Blocking lane, once armed: one write
/// at a time, so an older state can never land after a newer one, and the
/// options as they are when it runs, so the last change is what gets saved.
pub fn options_saver(tasks: &Tasks, user_data_directory: PathBuf) -> Trigger<SaveDebugOptions> {
    Trigger::new(
        tasks,
        Coalesce {
            settle: Duration::ZERO,
            min_interval: Duration::ZERO,
            max_delay: Duration::from_millis(200),
        },
        move || SaveDebugOptions {
            user_data_directory: user_data_directory.clone(),
        },
    )
}

#[derive(Debug)]
pub struct SaveDebugOptions {
    user_data_directory: PathBuf,
}

impl Task for SaveDebugOptions {
    type Output = ();

    fn name(&self) -> String {
        "Save the debug options".to_owned()
    }

    fn family(&self) -> Family {
        Family::Background
    }

    fn lane(&self) -> Lane {
        Lane::Blocking
    }

    /// The trigger's `max_delay` is the deadline.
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

    /// Switching an option then quitting at once must not lose it.
    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Finish
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Refused {
            why: "It saves the debug options just switched: cancelled, they would be lost at the next start".to_owned(),
        }
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        // Reported from here rather than returned: nobody awaits the
        // trigger's task.
        if let Err(error) = save_options(&self.user_data_directory) {
            task.main(|editor: &mut EditorState| editor.errors.report(error, None))
                .await?;
        }
        Ok(())
    }
}

fn save_options(user_data_directory: &Path) -> Result<()> {
    let path = options_file(user_data_directory);
    let options: Vec<&'static DebugOption> = all_options().collect();
    crate::files::write_file(&path, to_json(&options)?.as_bytes())
        .context("could not save the debug options")
        .fix("check the user data folder is writable")
}

/// Only the options that are on: every option starts off, so the file
/// lists what differs from the defaults and nothing else.
fn to_json(options: &[&DebugOption]) -> Result<String> {
    let on: BTreeMap<&str, bool> = options
        .iter()
        .filter(|option| option.is_on())
        .map(|option| (option.id, true))
        .collect();
    serde_json::to_string_pretty(&on).internal_context("the debug options do not serialize")
}

fn apply_json(text: &str, options: &[&DebugOption]) -> Result<Vec<String>> {
    let saved: BTreeMap<String, bool> = serde_json::from_str(text)?;
    let mut unknown = Vec::new();
    for (id, on) in saved {
        match options.iter().find(|option| option.id == id) {
            Some(option) => option.set(on),
            None => unknown.push(id),
        }
    }
    Ok(unknown)
}

fn options_file(user_data_directory: &Path) -> PathBuf {
    user_data_directory.join("debug_options.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    mod declared {
        utils::debug_options! {
            /// On in the round trip.
            pub ON: Toggle = "test.on";
            /// Off in the round trip.
            pub OFF: Toggle = "test.off";
        }
    }

    #[test]
    fn a_round_trip_keeps_only_the_options_that_are_on() {
        declared::ON.set(true);
        let json = to_json(declared::ALL).unwrap();
        assert!(json.contains("test.on") && !json.contains("test.off"));

        declared::ON.set(false);
        assert!(apply_json(&json, declared::ALL).unwrap().is_empty());
        assert!(declared::ON.is_on());
        assert!(!declared::OFF.is_on());
    }

    /// A file from a build that had other options still loads.
    #[test]
    fn an_unknown_id_is_reported_not_an_error() {
        let unknown = apply_json(r#"{ "test.gone": true }"#, declared::ALL).unwrap();
        assert_eq!(unknown, ["test.gone"]);
    }

    /// A user error, shown to the user: it says what to do about it.
    #[test]
    fn a_broken_file_is_a_user_error_with_a_fix() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(options_file(directory.path()), "not json").unwrap();
        let error = load_options(directory.path()).unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::User);
        assert!(!error.fixes().is_empty());
    }
}
