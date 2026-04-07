// See `Output System Implementation.md`

use utils::ImageSize;

/// Info about an available monitor, for display in the UI.
#[derive(Clone)]
pub struct MonitorInfo {
    pub id: MonitorId,
    pub width: u32,
    pub height: u32,
}

impl MonitorInfo {
    /// Display label for the UI, e.g. "DELL U2723QE — 3840x2160".
    pub fn display_label(&self) -> String {
        let name = self.id.name.as_deref().unwrap_or("Unknown");
        format!("{name} — {w}x{h}", w = self.width, h = self.height)
    }
}

pub type OutputId = u64;

#[derive(Clone)]
pub enum OutputKind {
    Window,
    Screen { monitor: MonitorId },
    Ndi,
}

/// Identifies a monitor by name + position, since tao has no stable monitor ID.
/// Matching: first try name+position, fallback to name only, fallback to position only.
/// UI displays: name (or "Unknown") + resolution (e.g. "DELL U2723QE — 3840x2160").
#[derive(Clone)]
pub struct MonitorId {
    pub name: Option<String>,
    pub position: (i32, i32),
}

#[derive(Clone)]
pub enum SizeConstraint {
    None,
    ForceSize { width: u32, height: u32 },
    ForceAspectRatio(f32),
}

#[derive(Clone)]
pub enum FramerateMode {
    VSync,
    Custom(f64),
    AsFastAsPossible,
}

/// Options specific to Window/Screen outputs (not NDI).
#[derive(Clone)]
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

#[derive(Clone)]
pub struct OutputConfig {
    pub id: OutputId,
    pub name: String,
    pub kind: OutputKind,
    pub size_constraint: SizeConstraint,
    pub framerate: FramerateMode,
    pub window_options: WindowOptions,
    pub preview_enabled: bool,
    // color_space (Auto) // Should it even be configurable? Maybe we should split OutputConfig (what the user choses), adn then we compute an Output with all the fields (actual framerate, colro space, fixed time vs real time, etc.) The Output doesn't depend on the kind at all (window vs spout vs video export)
    // alpha_space
}

impl OutputConfig {
    pub fn new_window(id: OutputId) -> Self {
        Self {
            id,
            name: format!("Output {id}"),
            kind: OutputKind::Window,
            size_constraint: SizeConstraint::None,
            framerate: FramerateMode::VSync,
            window_options: WindowOptions::default(),
            preview_enabled: true,
        }
    }
}
