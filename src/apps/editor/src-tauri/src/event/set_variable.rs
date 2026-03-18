use super::Event;
use crate::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct SetVariable {
    pub id: String,
    pub variable: Variable,
}

impl Event for SetVariable {
    fn event_id() -> &'static str {
        "set_variable"
    }
}
