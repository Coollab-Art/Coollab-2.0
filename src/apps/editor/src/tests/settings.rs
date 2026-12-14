//! The user's and the machine's settings: what a command sets is there after a
//! restart, and the files of every version still load.

use crate::command::CommandCompletion;
use crate::command::commands::{machine_settings, user_settings};
use crate::settings::{
    MACHINE_ID_MIGRATIONS, MachineSettings, RECENT_PROJECTS_MIGRATIONS, SettingsFile, UserSettings,
    WINDOW_PLACEMENT_MIGRATIONS,
};
use crate::test_harness::TestEditor;
use crate::theme::Theme;
use crate::window_placement::WindowPlacement;
use control::{AudioInputChoice, AudioInputDevice};
use persistence::Migration;
use serde::de::DeserializeOwned;
use serde_json::json;
use std::path::{Path, PathBuf};

fn set_user(editor: &mut TestEditor, id: &str, value: serde_json::Value) {
    editor.run_command(set_user_command(id, value)).unwrap();
}

fn set_user_command(id: &str, value: serde_json::Value) -> user_settings::Set {
    user_settings::Set {
        id: id.to_owned(),
        value,
    }
}

#[test]
fn a_setting_is_still_set_after_a_restart() {
    let mut editor = TestEditor::new();
    set_user(&mut editor, "user_name", json!("Jules"));
    editor
        .run_command(machine_settings::Set {
            id: "name".to_owned(),
            value: json!("laptop"),
        })
        .unwrap();

    let editor = editor.restart();
    assert_eq!(editor.settings().person(), "Jules (laptop)");
}

#[test]
fn null_puts_a_setting_back_to_its_default() {
    let mut editor = TestEditor::new();
    let default_name = editor.settings().user_name().to_owned();
    set_user(&mut editor, "user_name", json!("Jules"));
    set_user(&mut editor, "user_name", json!(null));
    assert_eq!(editor.settings().user, UserSettings::default());
    assert_eq!(editor.settings().user_name(), default_name);
}

#[test]
fn a_setting_that_does_not_exist_or_does_not_fit_is_refused() {
    let mut editor = TestEditor::new();
    for (id, value) in [("user_nam", json!("Jules")), ("user_name", json!(3))] {
        assert!(matches!(
            editor.try_run_command(set_user_command(id, value)).unwrap(),
            CommandCompletion::Unavailable { .. }
        ));
    }
    // The machine's id is not a setting.
    assert!(matches!(
        editor
            .try_run_command(machine_settings::Set {
                id: "id".to_owned(),
                value: json!("chosen"),
            })
            .unwrap(),
        CommandCompletion::Unavailable { .. }
    ));
}

#[test]
fn the_machine_keeps_the_id_it_drew_the_first_time() {
    let editor = TestEditor::new();
    let id = editor.settings().machine_id.clone();
    assert_eq!(id.len(), 16);
    let editor = editor.restart();
    assert_eq!(editor.settings().machine_id, id);
}

/// A file of each version, which every later one must read - and
/// `deny_unknown_fields` makes a field renamed without its migration fail here.
#[test]
fn every_versions_files_still_load() {
    let user: UserSettings = read_fixture("user_settings.v1.json5", UserSettings::MIGRATIONS);
    assert_eq!(user.user_name.as_deref(), Some("Jules"));
    let machine: MachineSettings =
        read_fixture("machine_settings.v1.json5", MachineSettings::MIGRATIONS);
    assert_eq!(machine.name.as_deref(), Some("laptop"));
    let mixer = |id: Option<&str>| {
        AudioInputChoice::Device(AudioInputDevice {
            id: id.map(str::to_owned),
            name: "Mixer".to_owned(),
        })
    };
    assert_eq!(
        machine.audio_input,
        mixer(None),
        "a device saved by its name"
    );
    let machine: MachineSettings =
        read_fixture("machine_settings.v2.json5", MachineSettings::MIGRATIONS);
    assert_eq!(
        machine.audio_input,
        mixer(Some(
            "wasapi:{0.0.1.00000000}.{6f3d5b2e-0000-0000-0000-000000000000}"
        ))
    );
    let id: String = read_fixture("machine_id.v1.json5", MACHINE_ID_MIGRATIONS);
    assert_eq!(id, "0123456789abcdef");
    let recent: Vec<PathBuf> = read_fixture("recent_projects.v1.json5", RECENT_PROJECTS_MIGRATIONS);
    assert_eq!(recent, [PathBuf::from("C:/Projects/Waves")]);
    let placement: WindowPlacement =
        read_fixture("window_placement.v1.json5", WINDOW_PLACEMENT_MIGRATIONS);
    assert!(placement.maximized);
    assert_eq!(placement.monitor.area.x, 1920);
}

/// The fixture `name`, read from a copy: a file of an older version is kept beside it as a backup
/// as it is read, which must not land in the fixtures.
fn read_fixture<T: DeserializeOwned>(name: &str, migrations: &[Migration]) -> T {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join(name);
    let folder = tempfile::tempdir().unwrap();
    let copy = folder.path().join(name);
    std::fs::copy(fixture, &copy).unwrap();
    persistence::read_versioned(&copy, migrations)
        .unwrap()
        .unwrap()
}

/// The theme switches back and forth, and the editor draws in it.
#[test]
fn the_theme_switches_and_the_editor_follows() {
    let mut editor = TestEditor::new();
    assert_eq!(editor.settings().theme(), Theme::Dark);
    editor
        .run_command(user_settings::SetTheme { theme: None })
        .unwrap();
    editor.settle();
    assert_eq!(editor.settings().theme(), Theme::Light);
    let light_panel = Theme::Light.palette().medium;
    assert_eq!(
        editor.ui().ctx.global_style().visuals.panel_fill,
        light_panel
    );
    editor
        .run_command(user_settings::SetTheme { theme: None })
        .unwrap();
    assert_eq!(editor.settings().theme(), Theme::Dark);
}
