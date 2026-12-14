//! Adding a debug option is one entry in the `debug_options!` block below: a
//! doc comment (its description everywhere), a static, a kind (`Toggle`, read
//! with `is_on()`; `Window`, drawn in `windows.rs`'s `show_debug_views`; or
//! `Choice`, one of several named values, read with `choice()`)
//! and a dotted id prefixed by what it acts on, like command ids. It then
//! appears in the Debug menu, the palette, `debug_options.list` and
//! `debug_options.set`, and is saved. Why it is shaped this way:
//! `185-Debug Options.md`.

mod bake_decisions;
mod dummy_task;
mod hidden_entries;
mod menu;
mod profiler_frame_times;
mod profiler_op_profile;
mod profiler_scope_timings;
mod runtime_resources;
// Native only: a browser has no file to keep them in.
#[cfg(not(target_arch = "wasm32"))]
mod saved;
mod tasks_monitor;
mod value_changes;
mod windows;

pub use dummy_task::DummyTask;
pub use menu::DebugMenu;
#[cfg(not(target_arch = "wasm32"))]
pub use saved::{load_options, options_saver};
pub use windows::show_debug_views;

use utils::{DebugOption, Error, Result, user_error};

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
    /// Time every scope - each frame and its phases, each executed op, each
    /// task slice, each compile phase - while this window is open: count,
    /// median, 95th percentile and max per scope and thread.
    pub PROFILER_SCOPE_TIMINGS: Window = "profiler.scope_timings";
    /// What the GPU, the cache store and the process hold, now and over the
    /// last hour: a leak is a line that keeps rising.
    pub RUNTIME_RESOURCES: Window = "runtime.resources";
    /// Every op of the preview's last frame - the UiNode it serves, executed
    /// or served from the cache - with its recent CPU and GPU times.
    pub PROFILER_OP_PROFILE: Window = "profiler.op_profile";
    /// What the editor's frames take on the UI thread, phase by phase, the
    /// task slices by kind, and the frames that stood out.
    pub PROFILER_FRAME_TIMES: Window = "profiler.frame_times";
    /// The last values the preview's steps changed, newest first: which
    /// value, what to, and who wrote it.
    pub VALUE_CHANGES: Window = "values.changes";
    /// Every function the preview reads where a bake could happen: the
    /// UiNode it serves, how often it is read per point, what it costs, and
    /// whether it is read baked and why.
    pub BAKE_DECISIONS: Window = "bakes.decisions";
    /// The project's entries no list shows - the copies of library entries
    /// its UiNodes run, the default functions their unwired inputs place
    /// among them - each with where it comes from.
    pub PROJECT_HIDDEN_ENTRIES: Window = "project.hidden_entries";
    /// Fail every compile with a pretend user error at the previewed UiNode:
    /// the error over the preview, the UiNode's badge, "Show me where".
    pub FAULT_COMPILE: Toggle = "fault.compile_error";
    /// Fail every frame's render with a pretend internal error: the
    /// "please report this bug" block.
    pub FAULT_RENDER: Toggle = "fault.render_error";
    /// Cap the runtime's caches at a few megabytes, instead of what the GPU
    /// and the machine can hold: what is cached gets dropped all the time,
    /// so a bug in dropping it shows.
    pub CACHE_TINY_BUDGET: Toggle = "cache.tiny_budget";
    /// Pretend the GPU device is lost rendering the preview: it pauses, as after a GPU crash,
    /// until resumed - turning the option off leaves it paused.
    pub FAULT_GPU_DEVICE: Toggle = "fault.gpu_device_lost";
    /// Pretend the GPU runs out of memory at every render of a simulation: the preview and the
    /// widget renders halt, turned off as well, until an edit - or for the preview, a restart.
    pub FAULT_OUT_OF_GPU_MEMORY: Toggle = "fault.out_of_gpu_memory";
    /// Pretend the audio input can't be opened.
    pub FAULT_AUDIO_DEVICE: Toggle = "fault.audio_device";
    /// Pretend the render is degraded by a feature we don't support: a
    /// warning in the Errors window, with "Ask for it".
    pub FAULT_RENDER_WARNING: Toggle = "fault.render_warning";
}

/// Every option the editor shows - its own, then those of the packages it
/// uses.
pub fn all_options() -> impl Iterator<Item = &'static DebugOption> {
    (ALL.iter())
        .chain(runtime::debug_options::ALL)
        .chain(compiler::debug_options::ALL)
        .copied()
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
    let words = |text: &str| utils::capitalized(&text.replace(['_', '.'], " "));
    if group.is_empty() {
        words(name)
    } else {
        format!("{}: {}", words(group), words(name))
    }
}

pub fn switch_all_off() {
    for option in all_options() {
        option.switch_off();
    }
}

pub fn options_on() -> Vec<&'static str> {
    all_options()
        .filter(|option| option.is_on())
        .map(|option| option.id)
        .collect()
}

/// `result`, or while `option` is on, the error `pretend` makes: how a
/// `fault.*` option stands in for a real failure, where the real result goes,
/// so turning it off clears the error as fixing the cause would.
pub fn or_pretend<T>(
    option: &DebugOption,
    result: Result<T>,
    pretend: impl FnOnce() -> Error,
) -> Result<T> {
    if option.is_on() {
        Err(pretend())
    } else {
        result
    }
}

/// What an option does outside the code that reads it, applied whenever the
/// options change: `log.verbose` switches the log's filter.
pub fn apply_effects() {
    #[cfg(not(target_arch = "wasm32"))]
    crate::logging::set_verbose(LOG_VERBOSE.is_on());
}
