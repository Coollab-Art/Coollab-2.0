use super::Event;
use serde::Serialize;

#[derive(Serialize, Debug, Clone)]
pub struct LogMessage {
    pub title: String,
    pub content: String,
}

impl Event for LogMessage {
    fn event_id() -> &'static str {
        "log_message"
    }
}
