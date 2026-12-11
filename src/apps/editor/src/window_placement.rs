//! Where the window was when the editor last ran, to open it there again: on
//! the same monitor, at the same place and size, maximized if it was. Kept per
//! machine (`Settings::window_placement`), in the desktop's physical pixels. A
//! monitor that is gone, or no longer at the same place or resolution, opens
//! the window maximized on the primary monitor, as on a first start.

use serde::{Deserialize, Serialize};
use utils::Clamped;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::monitor::MonitorHandle;
use winit::window::Window;

/// The window's size before anything was remembered, when it is maximized
/// on a monitor it never left maximized.
const FIRST_SIZE: Size = Size {
    width: 1280,
    height: 720,
};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct WindowPlacement {
    /// The monitor the window was on.
    pub monitor: Monitor,
    /// The window neither maximized nor minimized: what unmaximizing gives
    /// back. `None` when it has only ever been maximized.
    pub normal: Option<NormalWindow>,
    pub maximized: bool,
}

/// A monitor, told apart from the others by all of it: one at another place
/// or another resolution is another monitor.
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

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

/// Where to open the window, in the desktop's physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Opening {
    pub outer_x: i32,
    pub outer_y: i32,
    pub inner: Size,
    pub maximized: bool,
}

/// Where `saved` opens the window among `monitors`, all of it on its
/// monitor: a window bigger than the monitor shrinks to it, one partly off it
/// moves onto it. `None` when its monitor is not among them.
pub fn where_to_open(saved: &WindowPlacement, monitors: &[Monitor]) -> Option<Opening> {
    let monitor = monitors.iter().find(|monitor| **monitor == saved.monitor)?;
    let normal = saved.normal.unwrap_or_else(|| {
        // Centred, so that unmaximizing it shows it whole.
        let outer = Area {
            x: monitor.area.x + half_of_difference(monitor.area.width, FIRST_SIZE.width),
            y: monitor.area.y + half_of_difference(monitor.area.height, FIRST_SIZE.height),
            width: FIRST_SIZE.width,
            height: FIRST_SIZE.height,
        };
        NormalWindow {
            outer,
            inner: FIRST_SIZE,
        }
    });
    let width = normal.outer.width.min(monitor.area.width);
    let height = normal.outer.height.min(monitor.area.height);
    let borders_width = normal.outer.width.saturating_sub(normal.inner.width);
    let borders_height = normal.outer.height.saturating_sub(normal.inner.height);
    Some(Opening {
        outer_x: clamp_into(normal.outer.x, width, monitor.area.x, monitor.area.width),
        outer_y: clamp_into(normal.outer.y, height, monitor.area.y, monitor.area.height),
        inner: Size {
            width: width.saturating_sub(borders_width).max(1),
            height: height.saturating_sub(borders_height).max(1),
        },
        maximized: saved.maximized,
    })
}

/// `start` moved so that `[start, start + length]` lies within
/// `[range_start, range_start + range_length]`, `length` being at most
/// `range_length`.
fn clamp_into(start: i32, length: u32, range_start: i32, range_length: u32) -> i32 {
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
        let opening = where_to_open(&saved, &[primary, second]).unwrap();
        assert_eq!(
            opening,
            Opening {
                outer_x: 2000,
                outer_y: 100,
                inner: Size {
                    width: 984,
                    height: 762
                },
                maximized: false,
            }
        );
    }

    #[test]
    fn a_monitor_gone_or_at_another_resolution_opens_nothing() {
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
        let opening = where_to_open(&saved, std::slice::from_ref(&second)).unwrap();
        assert_eq!((opening.outer_x, opening.outer_y), (3040, 480));
        // Bigger than the monitor, and above and left of it.
        let saved = placement(second.clone(), Some(normal(-100, -50, 3000, 2000)), false);
        let opening = where_to_open(&saved, std::slice::from_ref(&second)).unwrap();
        assert_eq!((opening.outer_x, opening.outer_y), (1920, 0));
        assert_eq!(
            opening.inner,
            Size {
                width: 1904,
                height: 1042
            }
        );
    }

    #[test]
    fn a_window_only_ever_maximized_opens_maximized_on_its_monitor() {
        let second = monitor("2", 1920, 2560, 1440);
        let saved = placement(second.clone(), None, true);
        let opening = where_to_open(&saved, &[monitor("1", 0, 1920, 1080), second]).unwrap();
        assert!(opening.maximized);
        assert!((1920..1920 + 2560).contains(&opening.outer_x));
    }
}
