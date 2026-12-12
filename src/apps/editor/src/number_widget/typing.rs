use super::Field;
use egui::emath::Numeric;
use egui::text::{CCursor, CCursorRange};
use egui::text_edit::TextEditState;
use egui::{Context, Event, Id, Key, Rect, Response, Stroke, TextEdit, Ui};
use utils::Error;

/// The text being typed, in the widget's memory, and why the last try did
/// not evaluate.
#[derive(Clone, Debug, Default)]
pub(super) struct Typing {
    pub(super) text: String,
    /// What it started from: left as it is, it commits nothing - neither the
    /// value rounded as shown, nor the old value over one set meanwhile
    /// (by an agent).
    pub(super) initial_text: String,
    pub(super) refused: Option<Error>,
    pub(super) focus_requested: bool,
}

impl<T: Numeric> Field<'_, '_, T> {
    /// The field being typed into, and the value typed once committed: Enter
    /// or leaving it commits, Escape cancels; an expression that does not
    /// evaluate keeps it open on Enter, framed in the error colour, and is
    /// dropped on leaving.
    pub(super) fn typing(
        &self,
        ui: &mut Ui,
        id: Id,
        rect: Rect,
        mut typing: Typing,
    ) -> (Option<f64>, Response) {
        let typing_id = id.with("typing");
        let mut response = ui.put(
            rect,
            TextEdit::singleline(&mut typing.text)
                .id(id.with("edit"))
                .align(egui::Align2::CENTER_CENTER)
                .background_color(ui.visuals().extreme_bg_color),
        );
        if let Some(refused) = &typing.refused {
            let frame = Stroke::new(1.5, ui.visuals().error_fg_color);
            ui.painter()
                .rect_stroke(rect, 2.0, frame, egui::StrokeKind::Outside);
            response = response.on_hover_ui(|ui| {
                ui.label(refused.to_string());
            });
        }
        if !typing.focus_requested {
            response.request_focus();
            select_all(ui.ctx(), id.with("edit"), &typing.text);
            typing.focus_requested = true;
        }
        let (escaped, entered) = ui.input(|input| {
            let entered = (input.events.iter()).any(|event| {
                matches!(
                    event,
                    Event::Key {
                        key: Key::Enter,
                        pressed: true,
                        ..
                    }
                )
            });
            (input.key_pressed(Key::Escape), entered)
        });
        if !response.lost_focus() {
            ui.data_mut(|data| data.insert_temp(typing_id, typing));
            return (None, response);
        }
        ui.data_mut(|data| data.remove::<Typing>(typing_id));
        if escaped {
            return (None, response);
        }
        match self.widget.shown.parse(&typing.text) {
            Ok(_) if typing.text == typing.initial_text => (None, response),
            Ok(typed) => {
                let typed = self.typed_written(typed);
                if typed == self.widget.value.to_f64() {
                    return (None, response);
                }
                response.mark_changed();
                (Some(typed), response)
            }
            Err(refused) if entered => {
                typing.refused = Some(refused);
                typing.focus_requested = false;
                ui.data_mut(|data| data.insert_temp(typing_id, typing));
                (None, response)
            }
            Err(_) => (None, response),
        }
    }
}

/// Selects all of `text` in the text edit `edit_id`, so typing replaces it.
fn select_all(ctx: &Context, edit_id: Id, text: &str) {
    let mut state = TextEditState::load(ctx, edit_id).unwrap_or_default();
    let all = CCursorRange::two(CCursor::new(0), CCursor::new(text.chars().count()));
    state.cursor.set_char_range(Some(all));
    state.store(ctx, edit_id);
}
