// See `63-NDI Output.md`

use serde::{Deserialize, Serialize};
use utils::ImageSize;

/// Info about an available monitor, for display in the UI.
#[derive(Clone)]
pub struct MonitorInfo {
    pub id: MonitorId,
    pub size: ImageSize,
}

impl MonitorInfo {
    /// Display label for the UI, e.g. "DELL U2723QE - 3840x2160".
    pub fn display_label(&self) -> String {
        let name = self.id.name.as_deref().unwrap_or("Unknown");
        format!(
            "{name} - {w}x{h}",
            w = self.size.width,
            h = self.size.height
        )
    }
}

pub type OutputId = u64;

/// What the rendered frames go to. The editor lets users add any number of
/// outputs, each with its own kind and configuration. See
/// `62-Output System.md` and `63-NDI Output.md`.
#[derive(Clone, Serialize, Deserialize)]
pub enum OutputKind {
    Window {
        size: SizeConstraint,
        framerate: FramerateMode,
        options: WindowOptions,
    },
    Screen {
        monitor: MonitorId,
        size: SizeConstraint,
        framerate: FramerateMode,
        options: WindowOptions,
    },
    Ndi {
        size: ImageSize,
        /// NDI always uses clock_video = true (NDI handles frame pacing).
        framerate: f64,
    },
}

/// Identifies a monitor by name + position, since tao has no stable monitor ID.
/// Matching: first try name+position, fallback to name only, fallback to position only.
/// UI displays: name (or "Unknown") + resolution (e.g. "DELL U2723QE - 3840x2160").
#[derive(Clone, Serialize, Deserialize)]
pub struct MonitorId {
    pub name: Option<String>,
    pub position: (i32, i32),
}

/// How an output's render-target size relates to the underlying surface size.
/// `ForceSize` and `ForceAspectRatio` letterbox if needed.
#[derive(Clone, Serialize, Deserialize)]
pub enum SizeConstraint {
    None,
    ForceSize(ImageSize),
    ForceAspectRatio(f32),
}

/// How an output's render thread paces frames.
#[derive(Clone, Serialize, Deserialize)]
pub enum FramerateMode {
    VSync,
    Custom(f64),
    AsFastAsPossible,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct WindowOptions {
    pub always_on_top: bool,
    pub cursor_visible: bool,
}

impl Default for WindowOptions {
    fn default() -> Self {
        Self {
            always_on_top: false,
            cursor_visible: true,
        }
    }
}

/// One configured output (window, screen, NDI, ...). Identified by `id` so
/// references survive renames; `name` is the user-facing label. Persisted as
/// part of the project file.
#[derive(Clone, Serialize, Deserialize)]
pub struct OutputConfig {
    pub id: OutputId,
    pub name: String,
    pub kind: OutputKind,
    pub preview_enabled: bool,
    // color_space (Auto) // Should it even be configurable? Maybe we should split OutputConfig (what the user choses), adn then we compute an Output with all the fields (actual framerate, colro space, fixed time vs real time, etc.) The Output doesn't depend on the kind at all (window vs spout vs video export)
    // alpha_space
}

impl OutputConfig {
    pub fn new_window(id: OutputId) -> Self {
        Self {
            id,
            name: format!("Output {id}"),
            kind: OutputKind::Window {
                size: SizeConstraint::None,
                framerate: FramerateMode::VSync,
                options: WindowOptions::default(),
            },
            preview_enabled: true,
        }
    }

    pub fn new_ndi(id: OutputId) -> Self {
        Self {
            id,
            name: format!("NDI {id}"),
            kind: OutputKind::Ndi {
                size: ImageSize {
                    width: 1920,
                    height: 1080,
                },
                framerate: 60.0,
            },
            preview_enabled: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitor_info_label_includes_name_and_dimensions() {
        let info = MonitorInfo {
            id: MonitorId {
                name: Some("DELL U2723QE".to_owned()),
                position: (0, 0),
            },
            size: ImageSize {
                width: 3840,
                height: 2160,
            },
        };
        let label = info.display_label();
        assert!(label.contains("DELL U2723QE"));
        assert!(label.contains("3840"));
        assert!(label.contains("2160"));
    }

    #[test]
    fn monitor_info_label_is_non_empty_when_name_missing() {
        let info = MonitorInfo {
            id: MonitorId {
                name: None,
                position: (100, 200),
            },
            size: ImageSize {
                width: 1920,
                height: 1080,
            },
        };
        let label = info.display_label();
        // Still useful to display - must include the dimensions even without a name.
        assert!(label.contains("1920"));
        assert!(label.contains("1080"));
        assert!(!label.is_empty());
    }
}
