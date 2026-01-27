pub mod set_variable;
pub use set_variable::*;

// Event
pub trait Event {
    fn event_id() -> &'static str;
}

// SendableEvent
use serde::Serialize;
use tauri::{AppHandle, Emitter};

pub trait SendableEvent {
    fn send(&self, app: AppHandle);
}

impl<T> SendableEvent for T
where
    T: Event + Serialize,
{
    fn send(&self, app: AppHandle) {
        app.emit(T::event_id(), self).unwrap();
    }
}
