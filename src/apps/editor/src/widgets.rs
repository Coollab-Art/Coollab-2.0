//! Our forms of the egui calls whose plain form makes a UI mistake easy: a
//! disabled widget that doesn't say why, a placeholder that reads as text
//! already typed in. The editor's `clippy.toml` forbids the plain forms, so
//! nobody has to remember these.

use crate::theme::with_alpha;
use egui::{Response, RichText, TextEdit, Ui, Widget};

/// Whether a widget can be used, and if not, why: the reason is shown on
/// hover, so a greyed-out control never leaves the user guessing.
pub enum Enabled {
    Yes,
    No {
        /// What to do about it, not just what is wrong.
        why: String,
    },
}

impl Enabled {
    /// `Yes` when `condition` holds, else `No` with `why`.
    pub fn when(condition: bool, why: impl Into<String>) -> Self {
        if condition {
            Enabled::Yes
        } else {
            Enabled::No { why: why.into() }
        }
    }
}

/// `widget`, disabled with its reason on hover unless `enabled` says yes.
pub fn add_enabled(ui: &mut Ui, enabled: Enabled, widget: impl Widget) -> Response {
    match enabled {
        Enabled::Yes => ui.add(widget),
        #[expect(
            clippy::disallowed_methods,
            reason = "this is the wrapper the lint sends callers to"
        )]
        Enabled::No { why } => ui.add_enabled(false, widget).on_disabled_hover_text(why),
    }
}

/// What `add` adds, disabled with its reason on hover unless `enabled` says
/// yes: for a group of widgets, or one drawn by a function of ours.
pub fn enabled_scope<R>(ui: &mut Ui, enabled: Enabled, add: impl FnOnce(&mut Ui) -> R) -> R {
    match enabled {
        Enabled::Yes => add(ui),
        Enabled::No { why } => {
            #[expect(
                clippy::disallowed_methods,
                reason = "this is the wrapper the lint sends callers to"
            )]
            let scope = ui.add_enabled_ui(false, add);
            scope.response.on_disabled_hover_text(why);
            scope.inner
        }
    }
}

/// `text_edit`, showing `placeholder` while empty in a style that never reads
/// as a value already typed in: italic, and dimmer than any real text. egui
/// colors a hint with the weak text color, which is close to the text's.
pub fn text_field(ui: &mut Ui, text_edit: TextEdit<'_>, placeholder: &str) -> Response {
    ui.scope(|ui| {
        let dimmed = with_alpha(ui.visuals().text_color(), 0.35);
        ui.visuals_mut().weak_text_color = Some(dimmed);
        #[expect(
            clippy::disallowed_methods,
            reason = "this is the wrapper the lint sends callers to"
        )]
        let text_edit = text_edit.hint_text(RichText::new(placeholder).italics());
        text_edit.ui(ui)
    })
    .inner
}
