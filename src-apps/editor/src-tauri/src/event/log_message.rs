use super::Event;
use serde::{Deserialize, Serialize}; // TODO do we need Deserialize? Only if we really need to listen to the event on Rust side

#[derive(Deserialize, Serialize, Debug, Clone)]
pub enum LogLevel {
    Info,
    Warn,
    Error,
}

#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct LogMessage {
    pub short_message: String,
    pub details: String,
    pub level: LogLevel,
}

impl Event for LogMessage {
    fn event_id() -> &'static str {
        "log_message"
    }
}
