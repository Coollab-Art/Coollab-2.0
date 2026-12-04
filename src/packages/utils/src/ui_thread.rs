use std::cell::Cell;

thread_local! {
    static IS_UI_THREAD: Cell<bool> = const { Cell::new(false) };
}

/// The calling thread running the app's UI - a frame, a command - while it lives: slow work then
/// refuses to run on it, in a debug build ([`debug_assert_off_ui_thread`]). A scope rather than a
/// mark for the thread's life, so a test thread is the UI thread only where it stands in for it
/// (`320-UI Thread Guard.md`).
#[must_use = "the thread is the UI thread only while the scope lives"]
pub struct UiThreadScope {
    was_ui_thread: bool,
}

impl UiThreadScope {
    pub fn enter() -> Self {
        let was_ui_thread = IS_UI_THREAD.with(|is_ui_thread| is_ui_thread.replace(true));
        Self { was_ui_thread }
    }
}

impl Drop for UiThreadScope {
    fn drop(&mut self) {
        IS_UI_THREAD.with(|is_ui_thread| is_ui_thread.set(self.was_ui_thread));
    }
}

/// Whether the calling thread is in a [`UiThreadScope`].
pub fn is_ui_thread() -> bool {
    IS_UI_THREAD.with(Cell::get)
}

/// Fails a debug build where `work` - slow work: a file read, a shader validated - runs on the UI
/// thread, whose frames it would drop (`guidelines/tasks.md`); nothing in a release build.
#[track_caller]
pub fn debug_assert_off_ui_thread(work: &str) {
    debug_assert!(
        !is_ui_thread(),
        "{work} on the UI thread: run it on a task (`guidelines/tasks.md`)"
    );
}
