use super::Event;
use crate::compiler::nodeslib::NodesLibrary;
use serde::Serialize;

#[derive(Serialize, Debug, Clone)]
pub struct InitNodesLibrary<'a>(pub &'a NodesLibrary);

impl<'a> Event for InitNodesLibrary<'a> {
    fn event_id() -> &'static str {
        "init_nodes_library"
    }
}
