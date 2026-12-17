//! The pointing hand over everything clickable. egui shows its
//! `Visuals::interact_cursor` only over a `Button`, which sets it itself: a
//! checkbox, a combo box, a collapsing header, a `Label` sensing clicks, a
//! `ui.interact` area keep the arrow. [`point_at_clickable`] shows it over
//! all of them.

use egui::Context;

/// Shows `Visuals::interact_cursor` when the pointer is over a control: an
/// enabled widget sensing clicks and focusable, which leaves out egui's
/// surfaces, sensing clicks without `Sense::FOCUSABLE` (a popup's or a
/// window's background, a scroll bar). Called before any widget is drawn,
/// so a widget setting its own cursor - a text field's I-beam, a drag's grab,
/// a resize - replaces it, and nothing while a drag is under way.
pub fn point_at_clickable(ctx: &Context) {
    let Some(cursor) = ctx.global_style().visuals.interact_cursor else {
        return;
    };
    if ctx.dragged_id().is_some() || ctx.pointer_hover_pos().is_none() {
        return;
    }
    let hovered: Vec<egui::Id> =
        ctx.interaction_snapshot(|snapshot| snapshot.hovered.iter().copied().collect());
    // TODO(Editor) no hand over a window's title bar, which senses a focusable click only for a
    // double-click to collapse it: the windows stay collapsible.
    // TODO(Editor) the keyframe editor, the colour ramp and the audio levels' plot are one
    // clickable strip each, all of it showing the hand: show it only over their keys, stops
    // and bands, and over the empty strip only where a click adds one.
    // HACK(Editor) `Sense::FOCUSABLE` stands for "a control" only because egui's own surfaces
    // happen to sense clicks without it. The root fix is egui showing `interact_cursor` itself, in
    // `Response`, for every enabled widget sensing clicks, as it does for a `Button` - an upstream
    // PR -, after which this whole module goes.
    let over_control = hovered.into_iter().any(|id| {
        ctx.read_response(id).is_some_and(|response| {
            response.enabled() && response.sense.senses_click() && response.sense.is_focusable()
        })
    });
    if over_control {
        ctx.set_cursor_icon(cursor);
    }
}

#[cfg(test)]
mod tests {
    use super::point_at_clickable;
    use crate::test_harness::primary_button;
    use egui::{CursorIcon, Event, Pos2, RawInput, Rect, Sense, Ui, pos2, vec2};

    const AREA: Rect = Rect::from_min_max(pos2(10.0, 10.0), pos2(60.0, 40.0));
    const INSIDE: Pos2 = pos2(30.0, 20.0);

    /// The cursor after the pointer goes through `events`, one frame each,
    /// over an area sensing `sense` that `draw` may give a cursor of its own.
    fn cursor_over(sense: Sense, events: &[Event], draw: impl Fn(&mut Ui)) -> CursorIcon {
        let ctx = egui::Context::default();
        ctx.all_styles_mut(|style| {
            style.visuals.interact_cursor = Some(CursorIcon::PointingHand);
        });
        let mut cursor = CursorIcon::Default;
        let frames = [Event::PointerMoved(INSIDE)].iter().chain(events);
        // A frame more for the widgets drawn last frame to be hovered.
        for event in frames.chain([&Event::PointerMoved(INSIDE)]) {
            let input = RawInput {
                events: vec![event.clone()],
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(200.0, 200.0))),
                ..RawInput::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                point_at_clickable(ui.ctx());
                let response = ui.interact(AREA, ui.scope_id().with("area"), sense);
                if response.hovered() || response.dragged() {
                    draw(ui);
                }
            });
            output.textures_delta.clear();
            cursor = output.platform_output.cursor_icon;
        }
        cursor
    }

    #[test]
    fn a_control_shows_the_hand() {
        assert_eq!(
            cursor_over(Sense::click(), &[], |_| {}),
            CursorIcon::PointingHand
        );
    }

    #[test]
    fn a_surface_keeps_the_arrow() {
        assert_eq!(
            cursor_over(Sense::CLICK | Sense::DRAG, &[], |_| {}),
            CursorIcon::Default
        );
    }

    #[test]
    fn a_cursor_of_its_own_wins() {
        let cursor = cursor_over(Sense::click(), &[], |ui| {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        });
        assert_eq!(cursor, CursorIcon::ResizeHorizontal);
    }

    #[test]
    fn a_drag_shows_no_hand() {
        let moves = [
            primary_button(INSIDE, true),
            Event::PointerMoved(pos2(50.0, 30.0)),
        ];
        assert_eq!(
            cursor_over(Sense::click_and_drag(), &moves, |_| {}),
            CursorIcon::Default
        );
    }
}
