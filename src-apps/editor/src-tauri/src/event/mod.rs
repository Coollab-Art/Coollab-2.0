mod set_variable;
pub use set_variable::*;
mod log_message;
pub use log_message::*;
mod init_nodes_library;
pub use init_nodes_library::*;
mod init_blackboard;
pub use init_blackboard::*;
mod online_shaders_batch;
pub use online_shaders_batch::*;

//
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Listener};

// Event
pub trait Event {
    fn event_id() -> &'static str;
}

// EmitableEvent
pub trait EmitableEvent {
    fn emit(&self, app: AppHandle);
}

impl<T> EmitableEvent for T
where
    T: Event + Serialize,
{
    fn emit(&self, app: AppHandle) {
        app.emit(T::event_id(), self).unwrap();
    }
}

// ListenableEvent
pub trait ListenableEvent<T: Event> {
    fn listen(app: AppHandle, callback: impl Fn(T) + Send + 'static) -> tauri::EventId;
}

impl<T> ListenableEvent<T> for T
where
    T: Event + for<'a> Deserialize<'a>,
{
    fn listen(app: AppHandle, callback: impl Fn(T) + Send + 'static) -> tauri::EventId {
        app.listen(T::event_id(), move |event: tauri::Event| {
            match serde_json::from_str::<T>(event.payload()) {
                Ok(deserialized_event) => {
                    callback(deserialized_event);
                }
                Err(error) => {
                    println!("Failed to deserialize event: {error}");
                }
            };
        })
    }
}
