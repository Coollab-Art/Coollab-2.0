use super::Event;
use runtime::variables::Blackboard;
use serde::Serialize;

#[derive(Serialize, Debug, Clone)]
pub struct InitBlackboard<'a>(pub &'a Blackboard);

impl<'a> Event for InitBlackboard<'a> {
    fn event_id() -> &'static str {
        "init_blackboard"
    }
}
