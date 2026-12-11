//! Where the window was when the editor last ran, to open it there again: on
//! the same monitor, at the same place and size, maximized if it was. Kept per
//! machine (`Settings::window_placement`), in the desktop's physical pixels. A
//! monitor that is gone, or no longer at the same place or resolution, opens
//! the window maximized on the primary monitor, as on a first start. Pure: the
//! window calls are `EditorWindow`'s.
//!
//! Where a window cannot know its position (Wayland), only whether it was
//! maximized is kept.

use serde::{Deserialize, Serialize};
use utils::Clamped;
<<<<<<< Updated upstream
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::monitor::MonitorHandle;
use winit::window::Window;

/// The window's size before anything was remembered, when it is maximized
/// on a monitor it never left maximized.
const FIRST_SIZE: Size = Size {
    width: 1280,
    height: 720,
};
=======
>>>>>>> Stashed changes

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct WindowPlacement {
    /// The monitor the window was on.
    pub monitor: Monitor,
    /// The window neither maximized nor minimized, on `monitor`: what
    /// unmaximizing gives back. `None` when it has only been maximized there.
    pub normal: Option<NormalWindow>,
    pub maximized: bool,
}

/// Two monitors are the same only if their name, position and resolution all
/// match: one moved, or set to another resolution, counts as another.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Monitor {
    pub name: Option<String>,
    pub area: Area,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct NormalWindow {
    /// With the title bar and the borders.
    pub outer: Area,
    /// Without them: what the window is asked for.
    pub inner: Size,
}

/// In the desktop's physical pixels.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// In physical pixels.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

/// What a window tells of itself.
pub struct Observed {
    pub monitor: Monitor,
    pub maximized: bool,
    /// `None` when maximized, or when the window cannot know its position.
    pub normal: Option<NormalWindow>,
}

impl WindowPlacement {
    /// `observed`, with the normal window `previous` kept, when `observed`
    /// has none and is on the same monitor: another monitor's would open the
    /// window anywhere on this one.
    pub fn of(observed: Observed, previous: Option<&Self>) -> Self {
        let normal = observed.normal.or_else(|| {
            previous
                .filter(|previous| previous.monitor == observed.monitor)
                .and_then(|previous| previous.normal)
        });
        Self {
            monitor: observed.monitor,
            normal,
            maximized: observed.maximized,
        }
    }
}

/// Where to open the window before maximizing it or not, in the desktop's
/// physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenAt {
    pub outer_x: i32,
    pub outer_y: i32,
    /// `None` keeps the size the window was made with.
    pub inner: Option<Size>,
}

/// Where `saved` opens the window among `monitors`, all of it on its
/// monitor: a window bigger than the monitor shrinks to it, one partly off it
/// moves onto it. `None` when its monitor is not among them.
pub fn where_to_open(saved: &WindowPlacement, monitors: &[Monitor]) -> Option<OpenAt> {
    let monitor = &monitors
        .iter()
        .find(|monitor| **monitor == saved.monitor)?
        .area;
    let Some(normal) = saved.normal else {
        return Some(OpenAt {
            outer_x: monitor.x,
            outer_y: monitor.y,
            inner: None,
        });
    };
    let width = normal.outer.width.min(monitor.width);
    let height = normal.outer.height.min(monitor.height);
    let borders_width = normal.outer.width.saturating_sub(normal.inner.width);
    let borders_height = normal.outer.height.saturating_sub(normal.inner.height);
    Some(OpenAt {
        outer_x: clamp_into(normal.outer.x, width, monitor.x, monitor.width),
        outer_y: clamp_into(normal.outer.y, height, monitor.y, monitor.height),
        inner: Some(Size {
            width: width.saturating_sub(borders_width).max(1),
            height: height.saturating_sub(borders_height).max(1),
        }),
    })
}

/// `start` moved so that `[start, start + length]` lies within
/// `[range_start, range_start + range_length]`; a longer `length` starts at
/// `range_start`.
fn clamp_into(start: i32, length: u32, range_start: i32, range_length: u32) -> i32 {
<<<<<<< Updated upstream
    let last_start = i64::from(range_start) + i64::from(range_length) - i64::from(length);
    // A window longer than the range starts at its start: `clamped`'s `min` wins.
    let clamped = i64::from(start).clamped(i64::from(range_start), last_start);
    i32::try_from(clamped).unwrap_or(range_start)
}

fn half_of_difference(outer: u32, inner: u32) -> i32 {
    i32::try_from(outer.saturating_sub(inner) / 2).unwrap_or(0)
}

/// Opens `window` where `saved` was, or maximized on the monitor it opens on
/// (the primary one) when there is nothing saved or its monitor is gone.
/// Before the window is shown, so it never appears anywhere else first.
pub fn place(window: &Window, saved: Option<&WindowPlacement>) {
    let monitors: Vec<Monitor> = window
        .available_monitors()
        .map(|handle| monitor(&handle))
        .collect();
    let Some(opening) = saved.and_then(|saved| where_to_open(saved, &monitors)) else {
        window.set_maximized(true);
        return;
    };
    // The position first: a monitor of another scale changes the size.
    window.set_outer_position(PhysicalPosition::new(opening.outer_x, opening.outer_y));
    let _ = window.request_inner_size(PhysicalSize::new(opening.inner.width, opening.inner.height));
    if opening.maximized {
        window.set_maximized(true);
    }
}

/// Where `window` is now, `previous` giving the normal window when it is
/// maximized. `None` when it is minimized, or on no monitor.
pub fn current(window: &Window, previous: Option<&WindowPlacement>) -> Option<WindowPlacement> {
    if window.is_minimized() == Some(true) {
        return None;
    }
    let monitor = monitor(&window.current_monitor()?);
    let maximized = window.is_maximized();
    let normal = if maximized {
        previous.and_then(|previous| previous.normal)
    } else {
        let position = window.outer_position().ok()?;
        let outer = window.outer_size();
        let inner = window.inner_size();
        Some(NormalWindow {
            outer: Area {
                x: position.x,
                y: position.y,
                width: outer.width,
                height: outer.height,
            },
            inner: Size {
                width: inner.width,
                height: inner.height,
            },
        })
    };
    Some(WindowPlacement {
        monitor,
        normal,
        maximized,
    })
}

fn monitor(handle: &MonitorHandle) -> Monitor {
    let position = handle.position();
    let size = handle.size();
    Monitor {
        name: handle.name(),
        area: Area {
            x: position.x,
            y: position.y,
            width: size.width,
            height: size.height,
        },
    }
=======
    let last_start = range_start.saturating_add_unsigned(range_length.saturating_sub(length));
    start.clamped(range_start, last_start)
>>>>>>> Stashed changes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(name: &str, x: i32, width: u32, height: u32) -> Monitor {
        Monitor {
            name: Some(name.to_owned()),
            area: Area {
                x,
                y: 0,
                width,
                height,
            },
        }
    }

    fn normal(x: i32, y: i32, width: u32, height: u32) -> NormalWindow {
        NormalWindow {
            outer: Area {
                x,
                y,
                width,
                height,
            },
            // A 30 pixels title bar, borders of 8.
            inner: Size {
                width: width - 16,
                height: height - 38,
            },
        }
    }

    fn placement(
        monitor: Monitor,
        normal: Option<NormalWindow>,
        maximized: bool,
    ) -> WindowPlacement {
        WindowPlacement {
            monitor,
            normal,
            maximized,
        }
    }

    #[test]
    fn a_window_on_the_second_monitor_opens_there_as_it_was() {
        let primary = monitor("1", 0, 1920, 1080);
        let second = monitor("2", 1920, 2560, 1440);
        let saved = placement(second.clone(), Some(normal(2000, 100, 1000, 800)), false);
        assert_eq!(
            where_to_open(&saved, &[primary, second]),
            Some(OpenAt {
                outer_x: 2000,
                outer_y: 100,
                inner: Some(Size {
                    width: 984,
                    height: 762
                }),
            })
        );
    }

    #[test]
    fn a_monitor_gone_or_at_another_resolution_has_nowhere_to_open() {
        let second = monitor("2", 1920, 2560, 1440);
        let saved = placement(second, Some(normal(2000, 100, 1000, 800)), true);
        assert_eq!(where_to_open(&saved, &[monitor("1", 0, 1920, 1080)]), None);
        assert_eq!(
            where_to_open(
                &saved,
                &[monitor("1", 0, 1920, 1080), monitor("2", 1920, 1920, 1080)]
            ),
            None
        );
    }

    #[test]
    fn a_window_partly_off_its_monitor_moves_onto_it_and_shrinks_to_fit() {
        let second = monitor("2", 1920, 1920, 1080);
        // Hanging off the right edge and below.
        let saved = placement(second.clone(), Some(normal(3500, 900, 800, 600)), false);
        let open_at = where_to_open(&saved, std::slice::from_ref(&second)).unwrap();
        assert_eq!((open_at.outer_x, open_at.outer_y), (3040, 480));
        // Bigger than the monitor, and above and left of it.
        let saved = placement(second.clone(), Some(normal(-100, -50, 3000, 2000)), false);
        let open_at = where_to_open(&saved, std::slice::from_ref(&second)).unwrap();
        assert_eq!((open_at.outer_x, open_at.outer_y), (1920, 0));
        assert_eq!(
            open_at.inner,
            Some(Size {
                width: 1904,
                height: 1042
            })
        );
    }

    #[test]
    fn a_window_only_ever_maximized_opens_on_its_monitor() {
        let second = monitor("2", 1920, 2560, 1440);
        let saved = placement(second.clone(), None, true);
        let open_at = where_to_open(&saved, &[monitor("1", 0, 1920, 1080), second]).unwrap();
        assert_eq!((open_at.outer_x, open_at.inner), (1920, None));
    }

    #[test]
    fn a_maximized_window_keeps_its_normal_window_only_on_the_same_monitor() {
        let first = monitor("1", 0, 1920, 1080);
        let second = monitor("2", 1920, 2560, 1440);
        let previous = placement(first.clone(), Some(normal(100, 100, 800, 600)), false);
        let maximized_on = |monitor: &Monitor| Observed {
            monitor: monitor.clone(),
            maximized: true,
            normal: None,
        };
        let here = WindowPlacement::of(maximized_on(&first), Some(&previous));
        assert_eq!(here.normal, previous.normal);
        let there = WindowPlacement::of(maximized_on(&second), Some(&previous));
        assert_eq!(there.normal, None);
    }
}
