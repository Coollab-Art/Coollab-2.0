use super::all_options;
use std::collections::BTreeMap;
use std::path::PathBuf;
use utils::{DebugOption, Result};

/// Switches on the options the saved file names. Returns the ids it names
/// that no option has any more, for the caller to warn about.
pub fn load_options() -> Result<Vec<String>> {
    let path = options_file()?;
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(format!(
                "could not read the debug options from {}: {error}",
                path.display()
            )
            .into());
        }
    };
    let options: Vec<&'static DebugOption> = all_options().collect();
    apply_json(&text, &options).map_err(|error| {
        format!(
            "{} is not a debug options file ({error}) - fix or delete it",
            path.display()
        )
        .into()
    })
}

pub fn save_options() -> Result<()> {
    let path = options_file()?;
    if let Some(directory) = path.parent() {
        std::fs::create_dir_all(directory)
            .map_err(|error| format!("could not create {}: {error}", directory.display()))?;
    }
    let options: Vec<&'static DebugOption> = all_options().collect();
    std::fs::write(&path, to_json(&options)?).map_err(|error| {
        format!(
            "could not save the debug options to {}: {error}",
            path.display()
        )
        .into()
    })
}

/// Only the options that are on: every option starts off, so the file
/// lists what differs from the defaults and nothing else.
fn to_json(options: &[&DebugOption]) -> Result<String> {
    let on: BTreeMap<&str, bool> = options
        .iter()
        .filter(|option| option.is_on())
        .map(|option| (option.id, true))
        .collect();
    Ok(serde_json::to_string_pretty(&on)?)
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

fn options_file() -> Result<PathBuf> {
    Ok(user_data_directory()?.join("debug_options.json"))
}

/// Where the editor keeps what it remembers between runs. A debug build
/// keeps it in the repository (`user-data/`, gitignored), so what is
/// switched on while developing never reaches an installed Coollab, and
/// two checkouts do not share it.
fn user_data_directory() -> Result<PathBuf> {
    if cfg!(debug_assertions) {
        return Ok(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../user-data"));
    }
    dirs::config_dir()
        .map(|directory| directory.join(editor_session::APP_FOLDER_NAME))
        .ok_or_else(|| {
            "no user configuration directory to save the debug options in (is HOME set?)".into()
        })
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
}
