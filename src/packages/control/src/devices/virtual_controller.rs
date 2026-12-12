use super::Events;
use crate::{Control, ControlEvent, ControlKind, DeviceName, Motion};
use utils::Clamped;

/// Sliders and buttons standing in for a controller, so mappings can be tried
/// without one: a device like any other, its moves queued with theirs. Its
/// window is the host's.
pub struct VirtualController {
    events: Events,
    slider_positions: [f64; SLIDER_COUNT],
    buttons_pressed: [bool; BUTTON_COUNT],
}

pub const SLIDER_COUNT: usize = 8;
pub const BUTTON_COUNT: usize = 8;

pub(super) fn device_name() -> DeviceName {
    DeviceName("Virtual controller".into())
}

impl VirtualController {
    pub(super) fn new(events: Events) -> Self {
        Self {
            events,
            slider_positions: [0.0; SLIDER_COUNT],
            buttons_pressed: [false; BUTTON_COUNT],
        }
    }

    pub fn slider_position(&self, index: usize) -> Option<f64> {
        self.slider_positions.get(index).copied()
    }

    pub fn is_pressed(&self, index: usize) -> bool {
        self.buttons_pressed.get(index).copied().unwrap_or(false)
    }

    /// Moves slider `index` to `position`, in [0, 1].
    pub fn move_slider(&mut self, index: usize, position: f64) {
        let Some(slot) = self.slider_positions.get_mut(index) else {
            return;
        };
        let position = position.clamped(0.0, 1.0);
        *slot = position;
        self.send(ControlKind::Slider(index as u8), Motion::Position(position));
    }

    /// Presses button `index`, or releases it.
    pub fn set_pressed(&mut self, index: usize, pressed: bool) {
        let Some(slot) = self.buttons_pressed.get_mut(index) else {
            return;
        };
        if *slot == pressed {
            return;
        }
        *slot = pressed;
        let motion = if pressed {
            Motion::Press
        } else {
            Motion::Release
        };
        self.send(ControlKind::Button(index as u8), motion);
    }

    /// The control of the virtual controller of this `kind`: `Slider(index)` or
    /// `Button(index)`, indexed from 0.
    pub fn control(kind: ControlKind) -> Control {
        Control {
            device: device_name(),
            channel: 0,
            kind,
        }
    }

    fn send(&self, kind: ControlKind, motion: Motion) {
        self.events.push(ControlEvent {
            control: Self::control(kind),
            motion,
        });
    }
}
