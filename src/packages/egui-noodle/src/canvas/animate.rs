//! Moving the view somewhere on its own - to a node the application points
//! at, to the whole graph - smoothly, and never against the user: any pan,
//! zoom or drag of theirs ends the animation at once.

use super::{Canvas, ViewState};
use crate::NodeIdentifier;
use egui::{Rangef, Rect};

/// How long a move takes. Short enough to feel immediate, long enough to
/// see where the view went.
const DURATION_SECONDS: f32 = 0.25;
/// Below this zoom a node's title is not readable, so framing a node zooms
/// in at least this far when it can.
const READABLE_ZOOM: f32 = 0.6;

pub(super) struct ViewAnimation {
    from: ViewState,
    to: ViewState,
    /// 0 at the start, 1 at the target.
    progress: f32,
}

impl<I: NodeIdentifier> Canvas<I> {
    /// The view that shows these nodes, with `margin` graph units around
    /// them, in the panel the canvas was last drawn into. The zoom changes
    /// only when it must: the nodes don't fit at the current one, or it is
    /// too small to read them. `None` when none of the nodes was drawn last
    /// frame, so there is nothing to frame.
    pub fn view_framing(
        &self,
        nodes: impl IntoIterator<Item = I>,
        margin: f32,
        zoom_range: Rangef,
    ) -> Option<ViewState> {
        let bounds = nodes
            .into_iter()
            .filter_map(|id| self.layout.nodes.get(&id).map(|node| node.rect))
            .reduce(|a, b| a.union(b))?
            .expand(margin);
        let panel_size = self.layout.viewport.size() * self.layout.to_global.scaling;
        if panel_size.x <= 0.0 || panel_size.y <= 0.0 {
            return None;
        }
        Some(frame_in(bounds, panel_size, self.view.zoom, zoom_range))
    }

    /// Starts moving the view to `target`, over [`DURATION_SECONDS`].
    pub fn animate_view_to(&mut self, target: ViewState) {
        self.animation = Some(ViewAnimation {
            from: self.view,
            to: target,
            progress: 0.0,
        });
    }

    pub fn is_view_animating(&self) -> bool {
        self.animation.is_some()
    }

    /// One frame of the animation, if one runs.
    pub(super) fn advance_view_animation(&mut self, ctx: &egui::Context) {
        let Some(animation) = &mut self.animation else {
            return;
        };
        let delta_time = ctx.input(|input| input.stable_dt);
        animation.progress = (animation.progress + delta_time / DURATION_SECONDS).min(1.0);
        self.view = interpolate(
            animation.from,
            animation.to,
            egui::emath::easing::cubic_out(animation.progress),
        );
        if animation.progress >= 1.0 {
            self.animation = None;
        } else {
            ctx.request_repaint();
        }
    }

    /// The user moved the view themselves: the animation must not fight them.
    pub(super) fn stop_animation_if_moved(&mut self, before: ViewState) {
        if self.view != before {
            self.animation = None;
        }
    }
}

/// The view framing `bounds` (graph space) in a panel of `panel_size`
/// screen pixels, keeping `current_zoom` where it can.
fn frame_in(
    bounds: Rect,
    panel_size: egui::Vec2,
    current_zoom: f32,
    zoom_range: Rangef,
) -> ViewState {
    let fit = (panel_size.x / bounds.width().max(1.0)).min(panel_size.y / bounds.height().max(1.0));
    let zoom = if current_zoom > fit {
        fit
    } else if current_zoom < READABLE_ZOOM {
        READABLE_ZOOM.min(fit)
    } else {
        current_zoom
    };
    ViewState {
        center: bounds.center(),
        // Not `Rangef::clamp`, which panics on a crossed range (`302-Clamped.md`).
        zoom: zoom.max(zoom_range.min).min(zoom_range.max),
    }
}

/// The zoom interpolates geometrically, so zooming in by 4x passes through
/// 2x halfway rather than 2.5x.
fn interpolate(from: ViewState, to: ViewState, t: f32) -> ViewState {
    ViewState {
        center: from.center.lerp(to.center, t),
        zoom: from.zoom * (to.zoom / from.zoom).powf(t),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Vec2, pos2, vec2};

    #[test]
    fn nodes_that_fit_are_only_panned_to() {
        let bounds = Rect::from_min_size(pos2(100.0, 100.0), vec2(200.0, 100.0));
        let view = frame_in(bounds, Vec2::new(800.0, 600.0), 1.5, Rangef::new(0.1, 10.0));
        assert_eq!(view.center, pos2(200.0, 150.0));
        assert_eq!(view.zoom, 1.5);
    }

    #[test]
    fn nodes_that_do_not_fit_zoom_out_until_they_do() {
        let bounds = Rect::from_min_size(pos2(0.0, 0.0), vec2(1600.0, 300.0));
        let view = frame_in(bounds, Vec2::new(800.0, 600.0), 1.5, Rangef::new(0.1, 10.0));
        assert_eq!(view.zoom, 0.5);
    }

    #[test]
    fn an_unreadable_zoom_is_raised_to_a_readable_one() {
        let bounds = Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 100.0));
        let view = frame_in(bounds, Vec2::new(800.0, 600.0), 0.1, Rangef::new(0.1, 10.0));
        assert_eq!(view.zoom, READABLE_ZOOM);
    }

    #[test]
    fn the_zoom_stays_in_range() {
        let bounds = Rect::from_min_size(pos2(0.0, 0.0), vec2(100_000.0, 100.0));
        let view = frame_in(bounds, Vec2::new(800.0, 600.0), 1.0, Rangef::new(0.2, 10.0));
        assert_eq!(view.zoom, 0.2);
    }

    #[test]
    fn the_animation_reaches_its_target_and_zooms_geometrically() {
        let from = ViewState {
            center: pos2(0.0, 0.0),
            zoom: 1.0,
        };
        let to = ViewState {
            center: pos2(100.0, 0.0),
            zoom: 4.0,
        };
        assert_eq!(interpolate(from, to, 0.0), from);
        assert_eq!(interpolate(from, to, 1.0), to);
        let halfway = interpolate(from, to, 0.5);
        assert!((halfway.zoom - 2.0).abs() < 1e-5);
    }

    #[test]
    fn a_move_by_the_user_ends_the_animation() {
        let mut canvas = Canvas::<u32>::new();
        canvas.animate_view_to(ViewState {
            center: pos2(50.0, 50.0),
            zoom: 2.0,
        });
        let before = canvas.view;
        canvas.stop_animation_if_moved(before);
        assert!(canvas.is_view_animating());
        canvas.view.pan_by_screen(vec2(10.0, 0.0));
        canvas.stop_animation_if_moved(before);
        assert!(!canvas.is_view_animating());
    }
}
