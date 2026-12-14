//! What the editor remembers about the person using it and the machine it
//! runs on, apart from the debug options: settings the user chooses, read as
//! explicit state, never as globals (`185-Debug Options.md`). Each lives in a
//! file of its own, versioned (`persistence`), in the folder matching whom it
//! belongs to (`Directories`). Why: `212-Settings Files and App Folders.md`.
//!
//! Read on the UI thread, in `EditorState::new` - the one exception to "no
//! file I/O on the UI thread": tiny local files needed before the first
//! frame. Saving is a task behind a `Trigger` per file (`save`). A file
//! refuses unknown keys, so a field renamed without its migration fails on
//! the fixtures in `fixtures/` rather than losing the user's value.

mod save;

pub use save::{SaveEditorFile, editor_file_saver, written_within};

use crate::directories::Directories;
use crate::random::random_id;
use crate::theme::Theme;
use crate::window_placement::WindowPlacement;
use control::AudioInputChoice;
use persistence::Migration;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tasks::{Coalesce, Tasks, Trigger};
use utils::{Error, OptionExt, Result, ResultExt, internal_error, user_error};

/// One settings file: what it holds, where it lives, how it is reached in
/// [`Settings`]. Its fields are its settings, each `None` until chosen.
pub trait SettingsFile: Serialize + DeserializeOwned + Default + Clone + 'static {
    /// For the task that saves it and its errors: "user settings".
    const WHAT: &'static str;
    const FILE: &'static str;
    const MIGRATIONS: &'static [Migration];
    fn folder(directories: &Directories) -> &Path;
    fn of(settings: &Settings) -> &Self;
    fn of_mut(settings: &mut Settings) -> (&mut Self, &Trigger<SaveEditorFile>);
}

/// Follows the person from machine to machine.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
// Unknown keys are an error: a field renamed without its migration fails on
// the fixtures rather than losing the user's value at the next save.
#[serde(default, deny_unknown_fields)]
pub struct UserSettings {
    /// How collaborators see this person. `None` takes the name the
    /// operating system knows them by.
    pub user_name: Option<String>,
    /// Files bigger than this are not copied into a project without asking:
    /// move, copy, or leave them where they are. `None` takes 50.
    pub import_ask_above_in_megabytes: Option<u64>,
    /// Show on each UiNode what it costs the preview: its typical time, and
    /// its share of the time a frame has on the display. `None` hides it.
    pub show_performance: Option<bool>,
    /// `None` takes the dark one.
    pub theme: Option<Theme>,
}

impl SettingsFile for UserSettings {
    const WHAT: &'static str = "user settings";
    const FILE: &'static str = "user_settings.json5";
    const MIGRATIONS: &'static [Migration] = &[];

    fn folder(directories: &Directories) -> &Path {
        &directories.user
    }

    fn of(settings: &Settings) -> &Self {
        &settings.user
    }

    fn of_mut(settings: &mut Settings) -> (&mut Self, &Trigger<SaveEditorFile>) {
        (&mut settings.user, &settings.user_saver)
    }
}

/// This computer only: never shared, even when the user's settings roam.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct MachineSettings {
    /// How collaborators see this machine. `None` takes the operating
    /// system's name for it.
    pub name: Option<String>,
    /// Which input device the live audio is: a device of this machine, so never in the shared
    /// project.
    pub audio_input: AudioInputChoice,
}

impl SettingsFile for MachineSettings {
    const WHAT: &'static str = "machine settings";
    const FILE: &'static str = "machine_settings.json5";
    const MIGRATIONS: &'static [Migration] = &[audio_input_by_device];

    fn folder(directories: &Directories) -> &Path {
        &directories.machine
    }

    fn of(settings: &Settings) -> &Self {
        &settings.machine
    }

    fn of_mut(settings: &mut Settings) -> (&mut Self, &Trigger<SaveEditorFile>) {
        (&mut settings.machine, &settings.machine_saver)
    }
}

/// Version 2 saves the audio input as a device, its id beside its name: version 1's
/// `{ Named: name }` becomes that device of an unknown id, found by its name.
fn audio_input_by_device(mut data: serde_json::Value) -> Result<serde_json::Value> {
    if let Some(choice) = data.get_mut("audio_input")
        && let Some(name) = choice.get("Named").cloned()
    {
        *choice = serde_json::json!({ "Device": { "id": null, "name": name } });
    }
    Ok(data)
}

/// The machine's id: drawn at random the first time Coollab runs here, then
/// kept - two machines of one person are two places their edits come from.
/// Not a setting, nobody chooses it, so it has a file of its own.
const MACHINE_ID_FILE: &str = "machine_id.json5";
pub const MACHINE_ID_MIGRATIONS: &[Migration] = &[];

/// The projects opened on this machine, the last one first: it is what the
/// editor opens at startup. Not a setting either.
const RECENT_PROJECTS_FILE: &str = "recent_projects.json5";
pub const RECENT_PROJECTS_MIGRATIONS: &[Migration] = &[];
const RECENT_PROJECTS_KEPT: usize = 10;

/// Where the window was when the editor last ran, to open it there again.
const WINDOW_PLACEMENT_FILE: &str = "window_placement.json5";
pub const WINDOW_PLACEMENT_MIGRATIONS: &[Migration] = &[];

/// Both settings files, what the editor remembers that nobody chooses - the
/// machine's id, the recent projects, where the window was - and what saves
/// each when it changes.
pub struct Settings {
    pub user: UserSettings,
    pub machine: MachineSettings,
    pub machine_id: String,
    pub recent_projects: Vec<PathBuf>,
    /// `None` until a visible window's placement has been remembered once.
    pub window_placement: Option<WindowPlacement>,
    /// The operating system's names for the person and the machine, asked
    /// once: on a machine in a company domain, asking can take a while.
    os_user_name: String,
    os_machine_name: String,
    user_saver: Trigger<SaveEditorFile>,
    machine_saver: Trigger<SaveEditorFile>,
    machine_id_saver: Trigger<SaveEditorFile>,
    recent_projects_saver: Trigger<SaveEditorFile>,
    window_placement_saver: Trigger<SaveEditorFile>,
}

impl Settings {
    /// Reads the files, on the UI thread: tiny local files the editor needs
    /// before its first frame, the one exception to "no file I/O on the UI
    /// thread" (`guidelines/editor.md`) - a migrated file's backup is written
    /// there too, once. A file that does not read is reported, and its
    /// defaults apply.
    pub fn load(
        directories: &Directories,
        tasks: &Tasks,
        problems: &mut Vec<Error>,
    ) -> Result<Self> {
        let machine_id_path = directories.machine.join(MACHINE_ID_FILE);
        let (machine_id, machine_is_new) =
            match read(&machine_id_path, MACHINE_ID_MIGRATIONS, problems) {
                Some(id) => (id, false),
                None => (new_machine_id()?, true),
            };
        let recent_projects_path = directories.machine.join(RECENT_PROJECTS_FILE);
        let window_placement_path = directories.machine.join(WINDOW_PLACEMENT_FILE);
        let settings = Self {
            window_placement: read(
                &window_placement_path,
                WINDOW_PLACEMENT_MIGRATIONS,
                problems,
            ),
            recent_projects: read(&recent_projects_path, RECENT_PROJECTS_MIGRATIONS, problems)
                .unwrap_or_default(),
            user: read_file::<UserSettings>(directories, problems),
            machine: read_file::<MachineSettings>(directories, problems),
            machine_id,
            os_user_name: whoami::realname()
                .or_else(|_| whoami::username())
                // Only ever shown, never used to find anything.
                .unwrap_or_else(|_| "Someone".to_owned()),
            os_machine_name: whoami::devicename()
                .or_else(|_| whoami::hostname())
                .unwrap_or_else(|_| "this machine".to_owned()),
            user_saver: saver::<UserSettings>(tasks, directories),
            machine_saver: saver::<MachineSettings>(tasks, directories),
            machine_id_saver: editor_file_saver(
                tasks,
                "machine id",
                machine_id_path,
                written_within(Duration::ZERO),
                |editor| {
                    persistence::encode_versioned(
                        MACHINE_ID_MIGRATIONS,
                        &editor.settings().machine_id,
                    )
                },
            ),
            recent_projects_saver: editor_file_saver(
                tasks,
                "recent projects",
                recent_projects_path,
                written_within(Duration::from_millis(100)),
                |editor| {
                    persistence::encode_versioned(
                        RECENT_PROJECTS_MIGRATIONS,
                        &editor.settings().recent_projects,
                    )
                },
            ),
            window_placement_saver: editor_file_saver(
                tasks,
                "window placement",
                window_placement_path,
                // Once a drag has stopped, not at each of its pixels.
                Coalesce {
                    settle: Duration::from_millis(500),
                    min_interval: Duration::ZERO,
                    max_delay: Duration::from_secs(5),
                },
                |editor| {
                    let placement = (editor.settings().window_placement.as_ref())
                        .internal_context("no window placement to save")?;
                    persistence::encode_versioned(WINDOW_PLACEMENT_MIGRATIONS, placement)
                },
            ),
        };
        if machine_is_new {
            // At once: it is what every later session must find.
            settings
                .machine_id_saver
                .arm()
                .internal_context("the new machine id could not be scheduled for saving")?;
        }
        Ok(settings)
    }

    /// Replaces one settings file's settings, and saves them soon.
    pub fn set<S: SettingsFile>(&mut self, settings: S) -> Result<()> {
        let (current, saver) = S::of_mut(self);
        *current = settings;
        saver
            .arm()
            .with_internal_context(|| format!("the {} could not be scheduled for saving", S::WHAT))
    }

    /// Puts `folder` first among the recent projects, `previous` - the
    /// folder it was saved from - leaving them.
    pub fn remember_project(&mut self, folder: &Path, previous: Option<&Path>) -> Result<()> {
        self.recent_projects
            .retain(|recent| recent != folder && Some(recent.as_path()) != previous);
        self.recent_projects.insert(0, folder.to_owned());
        self.recent_projects.truncate(RECENT_PROJECTS_KEPT);
        self.recent_projects_saver
            .arm()
            .internal_context("the recent projects could not be scheduled for saving")
    }

    /// Keeps where the window is now, for the next start.
    pub fn remember_window_placement(&mut self, placement: WindowPlacement) -> Result<()> {
        if self.window_placement.as_ref() == Some(&placement) {
            return Ok(());
        }
        self.window_placement = Some(placement);
        self.window_placement_saver
            .arm()
            .internal_context("the window placement could not be scheduled for saving")
    }

    /// Whether a change is waiting to be saved.
    #[cfg(any(test, feature = "test-support"))]
    pub fn is_saving(&self) -> bool {
        self.user_saver.is_armed()
            || self.machine_saver.is_armed()
            || self.machine_id_saver.is_armed()
            || self.recent_projects_saver.is_armed()
            || self.window_placement_saver.is_armed()
    }

    pub fn user_name(&self) -> &str {
        self.user.user_name.as_deref().unwrap_or(&self.os_user_name)
    }

    /// See [`UserSettings::import_ask_above_in_megabytes`].
    pub fn show_performance(&self) -> bool {
        self.user.show_performance.unwrap_or(false)
    }

    pub fn theme(&self) -> Theme {
        self.user.theme.unwrap_or_default()
    }

    pub fn import_ask_above_in_megabytes(&self) -> u64 {
        self.user.import_ask_above_in_megabytes.unwrap_or(50)
    }

    pub fn import_ask_above_in_bytes(&self) -> u64 {
        self.import_ask_above_in_megabytes() * 1_000_000
    }

    pub fn machine_name(&self) -> &str {
        self.machine
            .name
            .as_deref()
            .unwrap_or(&self.os_machine_name)
    }

    /// Who is editing, as collaborators see them: "Jules (laptop)".
    pub fn person(&self) -> String {
        format!("{} ({})", self.user_name(), self.machine_name())
    }
}

/// `settings` with its setting `id` set to `value` - `null` putting back the
/// default. A user error for a setting that does not exist or a value that
/// does not fit it.
pub fn with_setting<S: SettingsFile>(
    settings: &S,
    id: &str,
    value: serde_json::Value,
) -> Result<S> {
    let mut fields = fields(settings)?;
    if !fields.contains_key(id) {
        return Err(no_such_setting::<S>(id));
    }
    let value = match value {
        serde_json::Value::Null => self::fields(&S::default())?.remove(id).unwrap_or_default(),
        value => value,
    };
    fields.insert(id.to_owned(), value);
    serde_json::from_value(serde_json::Value::Object(fields)).map_err(|error| {
        user_error!("{error}")
            .context(format!("not a value for the setting '{id}'"))
            .fix(format!("see `{}` for what it takes", list_command::<S>()))
    })
}

/// Each setting with its value and its default, for `*.list`.
pub fn describe<S: SettingsFile>(settings: &S) -> Result<serde_json::Value> {
    let defaults = fields(&S::default())?;
    let settings: Vec<serde_json::Value> = fields(settings)?
        .into_iter()
        .map(|(id, value)| {
            let default = defaults
                .get(&id)
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            serde_json::json!({ "id": id, "value": value, "default": default })
        })
        .collect();
    Ok(serde_json::json!({ "settings": settings }))
}

fn no_such_setting<S: SettingsFile>(id: &str) -> Error {
    user_error!("there is no {} setting '{id}'", S::WHAT).fix(format!(
        "see `{}` for the settings there are",
        list_command::<S>()
    ))
}

fn list_command<S: SettingsFile>() -> String {
    format!("{}.list", S::WHAT.replace(' ', "_"))
}

fn fields<T: Serialize>(value: &T) -> Result<serde_json::Map<String, serde_json::Value>> {
    match serde_json::to_value(value).internal_context("settings do not serialize")? {
        serde_json::Value::Object(fields) => Ok(fields),
        _ => Err(internal_error!("settings serialize to an object")),
    }
}

fn read_file<S: SettingsFile>(directories: &Directories, problems: &mut Vec<Error>) -> S {
    read(
        &S::folder(directories).join(S::FILE),
        S::MIGRATIONS,
        problems,
    )
    .unwrap_or_default()
}

fn saver<S: SettingsFile>(tasks: &Tasks, directories: &Directories) -> Trigger<SaveEditorFile> {
    editor_file_saver(
        tasks,
        S::WHAT,
        S::folder(directories).join(S::FILE),
        written_within(Duration::from_millis(100)),
        |editor| persistence::encode_versioned(S::MIGRATIONS, S::of(editor.settings())),
    )
}

fn read<T: DeserializeOwned>(
    path: &Path,
    migrations: &[Migration],
    problems: &mut Vec<Error>,
) -> Option<T> {
    // TODO(Web) the browser's storage; until then a browser starts from the
    // defaults every time, without reporting it.
    if cfg!(target_arch = "wasm32") {
        return None;
    }
    persistence::read_versioned(path, migrations).unwrap_or_else(|error| {
        problems.push(error.context("the settings could not be read, so their defaults apply"));
        None
    })
}

fn new_machine_id() -> Result<String> {
    random_id().context("could not draw a random id for this machine")
}
