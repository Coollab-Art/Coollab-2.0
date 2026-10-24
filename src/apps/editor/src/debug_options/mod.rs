//! Adding a debug option is one entry in the `debug_options!` block below;
//! see `guidelines/editor.md`. Why it is shaped this way:
//! `185-Debug Options.md`.

mod menu;
// Native only: a browser has no file to keep them in.
mod dummy_task;
#[cfg(not(target_arch = "wasm32"))]
mod persistence;
mod tasks_monitor;
mod windows;

pub use dummy_task::DummyTask;
pub use menu::DebugMenu;
#[cfg(not(target_arch = "wasm32"))]
pub use persistence::{SaveDebugOptions, load_options, options_saver};
pub use windows::show_debug_views;

use utils::{DebugOption, Result, user_error};

utils::debug_options! {
    /// Log each recompilation of the preview, with what changed to cause it.
    pub LOG_RECOMPILES: Toggle = "preview.log_recompiles";
    /// Log what the packages do (every image loaded, every texture made,
    /// every invisible task): in the console and the log file alike.
    pub LOG_VERBOSE: Toggle = "log.verbose";
    /// Show as a toast every warning and error a library logs - wgpu,
    /// winit, cpal - which are otherwise only in the log (an error is also
    /// in the Errors window's history).
    pub LOG_TOAST_WARNINGS: Toggle = "log.toast_warnings";
    /// Outline the widget under the mouse, and show why it is laid out the
    /// way it is.
    // egui only has it in debug builds.
    #[cfg(debug_assertions)]
    pub EGUI_DEBUG_ON_HOVER: Toggle = "egui.debug_on_hover";
    /// egui's own debug views: its settings, the widget under the mouse, its
    /// memory and its textures.
    pub EGUI_INSPECTION: Window = "egui.inspection";
    /// Every background task, the invisible ones included: its family, lane,
    /// state, progress and timing, with cancel and pause.
    pub TASKS_MONITOR: Window = "tasks.monitor";
}

/// Every option the editor shows - its own, then those of the packages it
/// uses, once they declare some.
pub fn all_options() -> impl Iterator<Item = &'static DebugOption> {
    ALL.iter().copied()
}

/// The option named `id`. An unknown id lists what it could have been.
pub fn find_option(id: &str) -> Result<&'static DebugOption> {
    all_options().find(|option| option.id == id).ok_or_else(|| {
        let candidates = utils::list_by_similarity(id, all_options().map(|option| option.id));
        user_error!("no debug option named `{id}` - did you mean one of: {candidates}")
    })
}

/// What the UI calls an option: its id as words, `preview.log_recompiles`
/// being "Preview: Log recompiles".
pub fn label(option: &DebugOption) -> String {
    let (group, name) = option.id.rsplit_once('.').unwrap_or(("", option.id));
    let words = |text: &str| {
        let text = text.replace(['_', '.'], " ");
        let mut characters = text.chars();
        match characters.next() {
            Some(first) => first.to_uppercase().chain(characters).collect(),
            None => String::new(),
        }
    };
    if group.is_empty() {
        words(name)
    } else {
        format!("{}: {}", words(group), words(name))
    }
}

pub fn switch_all_off() {
    for option in all_options() {
        option.set(false);
    }
}

pub fn options_on() -> Vec<&'static str> {
    all_options()
        .filter(|option| option.is_on())
        .map(|option| option.id)
        .collect()
}

/// What an option does outside the code that reads it, applied whenever the
/// options change: `log.verbose` switches the log's filter.
pub fn apply_effects() {
    #[cfg(not(target_arch = "wasm32"))]
    crate::logging::set_verbose(LOG_VERBOSE.is_on());
}
