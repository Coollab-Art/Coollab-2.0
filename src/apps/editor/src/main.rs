//! `cargo run -p editor`: the editor, `editor::run`.

// No console window next to a released Coollab. Debug builds keep it, for the logs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    editor::run();
}
