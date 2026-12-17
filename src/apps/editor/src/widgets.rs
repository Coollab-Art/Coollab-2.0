//! The editor's own widgets: our forms of the egui calls whose plain form
//! makes a UI mistake easy - a disabled widget that doesn't say why, a
//! placeholder that reads as text already typed in - which the editor's
//! `clippy.toml` forbids, so nobody has to remember these; and the widgets
//! egui lacks.

use crate::theme::with_alpha;
use egui::{Color32, Response, RichText, TextEdit, Ui, Widget};
use std::any::Any;
use std::collections::BTreeSet;
use std::sync::Arc;
use utils::ranked_by_similarity;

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

    /// It, and `No` with `why` unless `condition` holds: the first reason found is the one shown.
    pub fn and_when(self, condition: bool, why: impl Into<String>) -> Self {
        match self {
            Enabled::Yes => Enabled::when(condition, why),
            no @ Enabled::No { .. } => no,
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

/// A text field editing `stored` without committing each keystroke: the
/// draft is kept in egui's memory under `draft_id` while the field has the
/// focus. Returns, once it loses it, the text typed, trimmed, when it
/// differs from `stored`.
pub fn text_field_committed_on_blur(
    ui: &mut Ui,
    draft_id: egui::Id,
    stored: &str,
    lines: Lines,
    placeholder: &str,
) -> (Response, Option<String>) {
    let mut text: String = ui
        .data(|data| data.get_temp(draft_id))
        .unwrap_or_else(|| stored.to_owned());
    let text_edit = match lines {
        Lines::One => TextEdit::singleline(&mut text),
        Lines::Several => TextEdit::multiline(&mut text),
    };
    let response = text_field(ui, text_edit, placeholder);
    let mut committed = None;
    if response.lost_focus() {
        ui.data_mut(|data| data.remove::<String>(draft_id));
        if text.trim() != stored {
            committed = Some(text.trim().to_owned());
        }
    } else if response.has_focus() {
        ui.data_mut(|data| data.insert_temp(draft_id, text));
    }
    (response, committed)
}

/// What a name renamed in place ([`rename_in_place`]) came to this frame.
#[derive(Debug, PartialEq)]
pub enum Renaming {
    /// Still typed.
    Typing,
    /// Escape pressed, or the field left with the name unchanged.
    Cancelled,
    /// The field left with another name: trimmed, maybe empty.
    Renamed(String),
}

/// A text field in place of a name, `stored`, holding the focus while `typed` is typed: until
/// Escape, or until the field is left.
pub fn rename_in_place(ui: &mut Ui, typed: &mut String, stored: &str, width: f32) -> Renaming {
    let response = ui.add(TextEdit::singleline(typed).desired_width(width));
    if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
        return Renaming::Cancelled;
    }
    if response.lost_focus() {
        let name = typed.trim();
        if name == stored {
            return Renaming::Cancelled;
        }
        return Renaming::Renamed(name.to_owned());
    }
    // Not on the frame it lost focus: requested then, the focus would stay on its id once the
    // name shown replaces it.
    response.request_focus();
    Renaming::Typing
}

/// How many lines a text field holds.
#[derive(Clone, Copy)]
pub enum Lines {
    One,
    Several,
}

/// What `compute` gives, worked out again only when `key` differs from the
/// one it was last worked out for under `id`, kept in egui's memory.
pub fn cached<K, T>(ctx: &egui::Context, id: egui::Id, key: K, compute: impl FnOnce() -> T) -> T
where
    K: Clone + PartialEq + Send + Sync + 'static,
    T: Clone + Send + Sync + 'static,
{
    if let Some((cached_key, cached)) = ctx.data(|data| data.get_temp::<(K, T)>(id))
        && cached_key == key
    {
        return cached;
    }
    let computed = compute();
    ctx.data_mut(|data| data.insert_temp(id, (key, computed.clone())));
    computed
}

/// Which way a row of [`tabs`] runs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TabsDirection {
    Horizontal,
    Vertical,
}

/// A row or a column of tabs, the one `selected` marked by an accent bar
/// rather than a button's frame, each in its `color` if it has one. Clicking
/// one selects it, a `greyed` one too, drawn dimmed: the caller shows why it
/// holds nothing usable. Returns the tab clicked this frame.
pub fn tabs<T: PartialEq + Copy>(
    ui: &mut Ui,
    selected: &mut T,
    labelled_tabs: &[(T, &str)],
    greyed: &[T],
    color: impl Fn(T) -> Option<Color32>,
    direction: TabsDirection,
) -> Option<T> {
    const BAR_WIDTH: f32 = 2.0;
    let mut clicked = None;
    let mut show = |ui: &mut Ui| {
        for (tab, label) in labelled_tabs {
            let is_selected = *selected == *tab;
            let mut text = RichText::new(*label);
            if is_selected {
                text = text.strong();
            }
            let color = color(*tab);
            if greyed.contains(tab) {
                text = text.weak();
            } else if let Some(color) = color {
                text = text.color(color);
            }
            let response = ui.add(egui::Button::selectable(is_selected, text).frame(false));
            if response.clicked() {
                *selected = *tab;
                clicked = Some(*tab);
            }
            if is_selected {
                let rect = response.rect;
                let bar = match direction {
                    TabsDirection::Horizontal => egui::Rect::from_min_max(
                        egui::pos2(rect.left(), rect.bottom() - BAR_WIDTH),
                        rect.right_bottom(),
                    ),
                    TabsDirection::Vertical => egui::Rect::from_min_max(
                        rect.left_top(),
                        egui::pos2(rect.left() + BAR_WIDTH, rect.bottom()),
                    ),
                };
                let accent = color.unwrap_or(ui.visuals().selection.stroke.color);
                ui.painter().rect_filled(bar, 0.0, accent);
            }
        }
    };
    match direction {
        TabsDirection::Horizontal => {
            ui.horizontal(|ui| show(ui));
        }
        TabsDirection::Vertical => {
            ui.vertical(|ui| show(ui));
        }
    }
    clicked
}

/// Values picked from an open set, as chips: each with a button removing
/// it, then a field adding what is typed on Enter, the suggestions closest
/// to it offered below while it has focus - `suggest` is asked only then.
/// Returns the new values on the frame they change, `None` otherwise.
pub fn chips_field(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    values: &BTreeSet<String>,
    suggest: impl FnOnce() -> Arc<Vec<String>>,
    placeholder: &str,
) -> Option<BTreeSet<String>> {
    const SUGGESTIONS_SHOWN: usize = 6;
    const MIN_SIMILARITY: f64 = 0.5;
    let id = ui.scope_id().with(id_salt);
    let mut changed = None;
    ui.horizontal_wrapped(|ui| {
        for value in values {
            let chip = egui::Button::new(format!("{value}  {}", egui_phosphor::regular::X)).small();
            if ui.add(chip).on_hover_text("Remove it").clicked() {
                changed = Some(
                    values
                        .iter()
                        .filter(|kept| *kept != value)
                        .cloned()
                        .collect(),
                );
            }
        }
    });
    let mut draft: String = ui.data(|data| data.get_temp(id)).unwrap_or_default();
    let field = text_field(ui, TextEdit::singleline(&mut draft).id(id), placeholder);
    let mut add = |value: &str| {
        let value = value.trim();
        if !value.is_empty() && !values.contains(value) {
            let mut added = values.clone();
            added.insert(value.to_owned());
            changed = Some(added);
        }
    };
    if field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
        add(&std::mem::take(&mut draft));
        field.request_focus();
    }
    let suggestions = if field.has_focus() {
        suggest()
    } else {
        Arc::default()
    };
    if !suggestions.is_empty() {
        let unpicked = (suggestions.iter()).filter(|suggestion| !values.contains(*suggestion));
        let offered: Vec<&String> = if draft.trim().is_empty() {
            unpicked.take(SUGGESTIONS_SHOWN).collect()
        } else {
            ranked_by_similarity(
                &draft,
                unpicked,
                |suggestion| [(suggestion.as_str(), 1.0)],
                MIN_SIMILARITY,
            )
            .into_iter()
            .take(SUGGESTIONS_SHOWN)
            .collect()
        };
        ui.horizontal_wrapped(|ui| {
            for suggestion in offered {
                if ui.small_button(suggestion).clicked() {
                    add(suggestion);
                    draft.clear();
                }
            }
        });
    }
    ui.data_mut(|data| data.insert_temp(id, draft));
    changed
}

/// A framed button showing `icon`, greyed with why unless `enabled` says yes: `label` is its name
/// for a screen reader, which would otherwise read the icon's glyph. What it does is the caller's
/// to say on hover.
pub fn icon_button(ui: &mut Ui, enabled: Enabled, icon: &str, label: &str) -> Response {
    let is_enabled = matches!(enabled, Enabled::Yes);
    let response = add_enabled(ui, enabled, egui::Button::new(icon));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, is_enabled, label));
    response
}

/// `menu` on a right-click of `response`'s widget, even greyed: a disabled widget senses no
/// click, so egui's `Response::context_menu` would never open on it.
pub fn context_menu(response: &Response, menu: impl FnOnce(&mut Ui)) {
    #[expect(
        clippy::disallowed_methods,
        reason = "this is the wrapper the lint sends callers to"
    )]
    response.container_context_menu(menu);
}

/// The payload dragged, taken from the drag if it is a `T` and the pointer was released this
/// frame - over its target, which the caller checks. egui's `DragAndDrop::take_payload`, which
/// `Response::dnd_release_payload` calls, takes a payload of any type, so a target asking for one
/// type drops a payload of another before the target taking it asks; this one leaves it.
pub fn released_payload<T: Any + Send + Sync>(ctx: &egui::Context) -> Option<Arc<T>> {
    if !ctx.input(|input| input.pointer.any_released()) {
        return None;
    }
    let payload = egui::DragAndDrop::payload::<T>(ctx)?;
    egui::DragAndDrop::clear_payload(ctx);
    Some(payload)
}

/// An icon standing for something on or off: no frame, only the icon, in
/// `ink` while on and faded while off. `name` is what it toggles, for
/// AccessKit, whatever its state; `hover` what clicking it does now.
/// Returns its response; a click is the caller's to turn into a change.
pub fn icon_toggle(
    ui: &mut Ui,
    icon: &str,
    on: bool,
    ink: Color32,
    name: &str,
    hover: &str,
) -> Response {
    let ink = if on { ink } else { with_alpha(ink, 0.35) };
    let response = ui
        .add(egui::Button::new(RichText::new(icon).color(ink)).frame(false))
        .on_hover_text(hover);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, name));
    response
}

/// An [`icon_toggle`] that is on and cannot be turned off here: dimmed, as
/// a disabled widget, and `hover` saying where it is set.
pub fn read_only_icon_toggle(
    ui: &mut Ui,
    icon: &str,
    ink: Color32,
    name: &str,
    hover: &str,
) -> Response {
    let why = Enabled::No {
        why: hover.to_owned(),
    };
    let response = add_enabled(
        ui,
        why,
        egui::Button::new(RichText::new(icon).color(ink)).frame(false),
    );
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, false, true, name));
    response
}

/// A `?` in a circle telling there is more to read on hover: `explanation`,
/// shown as its tooltip. Put it right after what it explains.
pub fn help_icon(ui: &mut Ui, explanation: &str) -> Response {
    let icon = egui::Label::new(RichText::new(egui_phosphor::regular::QUESTION).weak())
        .selectable(false)
        .sense(egui::Sense::hover());
    let response = ui.add(icon);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, explanation));
    response
        .on_hover_cursor(egui::CursorIcon::Help)
        .on_hover_text(explanation)
}
