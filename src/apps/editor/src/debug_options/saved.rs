use super::all_options;
use crate::settings::{SaveSettingsFile, settings_saver};
use persistence::Migration;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tasks::{Tasks, Trigger};
use utils::{DebugOption, Result};

const MIGRATIONS: &[Migration] = &[];

/// Switches on the options the file in `user_directory` names. Returns the
/// ids it names that no option has any more, or with a value it no longer
/// takes, for the caller to warn about:
/// an option is a tool that comes and goes, so a stale one is dropped with a
/// notice rather than refusing the file (`185-Debug Options.md`).
pub fn load_options(user_directory: &Path) -> Result<Vec<String>> {
    let saved: BTreeMap<String, SavedValue> =
        persistence::read_versioned(&options_file(user_directory), MIGRATIONS)?.unwrap_or_default();
    let options: Vec<&'static DebugOption> = all_options().collect();
    Ok(apply(saved, &options))
}

/// What saves the debug options once armed, as they are when it runs.
pub fn options_saver(tasks: &Tasks, user_directory: &Path) -> Trigger<SaveSettingsFile> {
    settings_saver(
        tasks,
        "debug options",
        options_file(user_directory),
        Duration::from_millis(200),
        |_| encode(&all_options().collect::<Vec<_>>()),
    )
}

/// What an option is saved as: on, or a choice's value by name.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(untagged)]
enum SavedValue {
    On(bool),
    Choice(String),
}

/// Only the options that are on: every option starts off, so the file
/// lists what differs from the defaults and nothing else.
fn encode(options: &[&DebugOption]) -> Result<Vec<u8>> {
    let on: BTreeMap<&str, SavedValue> = (options.iter())
        .filter(|option| option.is_on())
        .map(|option| {
            let value = match option.choice() {
                Some(choice) => SavedValue::Choice(choice.to_owned()),
                None => SavedValue::On(true),
            };
            (option.id, value)
        })
        .collect();
    persistence::encode_versioned(MIGRATIONS, &on)
}

/// A value an option no longer takes (a choice renamed, a toggle become a choice) is unknown
/// too: the option stays off.
fn apply(saved: BTreeMap<String, SavedValue>, options: &[&DebugOption]) -> Vec<String> {
    let mut unknown = Vec::new();
    for (id, value) in saved {
        let applied = match (options.iter().find(|option| option.id == id), value) {
            (Some(option), SavedValue::Choice(choice)) => option.set_choice(&choice).is_ok(),
            (Some(option), SavedValue::On(on)) if option.choice().is_none() => {
                option.set(on);
                true
            }
            (Some(_), SavedValue::On(_)) | (None, _) => false,
        };
        if !applied {
            unknown.push(id);
        }
    }
    unknown
}

fn options_file(user_directory: &Path) -> PathBuf {
    user_directory.join("debug_options.json5")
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
            /// Set to `b` in the round trip.
            pub CHOICE: Choice("off", "a", "b") = "test.choice";
        }
    }

    #[test]
    fn a_round_trip_keeps_only_the_options_that_are_on() {
        let directory = tempfile::tempdir().unwrap();
        let path = options_file(directory.path());
        declared::ON.set(true);
        declared::CHOICE.set_choice("b").unwrap();
        persistence::write(&path, &encode(declared::ALL).unwrap()).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("test.on") && !text.contains("test.off"));

        declared::ON.set(false);
        declared::CHOICE.set(false);
        let saved = persistence::read_versioned(&path, MIGRATIONS)
            .unwrap()
            .unwrap();
        assert!(apply(saved, declared::ALL).is_empty());
        assert!(declared::ON.is_on());
        assert!(!declared::OFF.is_on());
        assert_eq!(declared::CHOICE.choice(), Some("b"));
    }

    /// A file from a build that had other options still loads.
    #[test]
    fn an_unknown_id_is_reported_not_an_error() {
        let unknown = apply(
            BTreeMap::from([("test.gone".to_owned(), SavedValue::On(true))]),
            declared::ALL,
        );
        assert_eq!(unknown, ["test.gone"]);
    }

    /// The format of the first version, which every later one must read.
    #[test]
    fn the_first_versions_file_still_loads() {
        let saved: BTreeMap<String, SavedValue> = persistence::read_versioned(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/debug_options.v1.json5"),
            MIGRATIONS,
        )
        .unwrap()
        .unwrap();
        assert_eq!(saved.get("log.verbose"), Some(&SavedValue::On(true)));
    }
}
