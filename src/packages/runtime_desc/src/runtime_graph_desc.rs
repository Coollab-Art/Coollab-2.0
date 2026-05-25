use crate::prelude::*;
use variables::prelude::{NamedVariable, VariableId};

/// Describes an external input pin that the graph expects to receive from its parent.
#[derive(Debug, Clone)]
pub struct InputPinDesc {
    pub label: String,
}

/// The compiler's output: a complete description of a graph the runtime can
/// instantiate and execute. Contains nodes (in topological order, indexed by
/// `RuntimeNodeIndex`), shared resources (`PingPongTexture`), variables to
/// register on the Blackboard, and external input pins for sub-graphs (used by
/// the Switcher and PerChannel decorators). The `output_node_index` identifies
/// which node's output is the graph's final image.
#[derive(Debug, Clone, Default)]
pub struct RuntimeGraphDesc {
    pub output_node_index: Option<RuntimeNodeIndex>,
    pub nodes: Vec<RuntimeNodeDesc>,
    pub resources: Vec<ResourceDesc>,
    pub variables: Vec<(VariableId, NamedVariable)>,
    pub input_pins: Vec<InputPinDesc>,
}

impl RuntimeGraphDesc {
    pub fn add_node(&mut self, node_desc: RuntimeNodeDesc) -> RuntimeNodeIndex {
        let index = RuntimeNodeIndex(self.nodes.len());
        self.nodes.push(node_desc);
        index
    }

    pub fn add_resource(&mut self, resource_desc: ResourceDesc) -> ResourceIndex {
        let index = ResourceIndex(self.resources.len());
        self.resources.push(resource_desc);
        index
    }

    pub fn add_variable(&mut self, id: VariableId, desc: NamedVariable) {
        self.variables.push((id, desc));
    }

    pub fn set_output_node_index(&mut self, index: RuntimeNodeIndex) {
        self.output_node_index = Some(index);
    }

    pub fn add_input_pin(&mut self, label: String) -> usize {
        let index = self.input_pins.len();
        self.input_pins.push(InputPinDesc { label });
        index
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn dummy_load_image() -> RuntimeNodeDesc {
        RuntimeNodeDesc::LoadImage(RtnLoadImageDesc {
            label: None,
            path: PathBuf::from("placeholder.png"),
            is_hot_reloaded: false,
        })
    }

    #[test]
    fn add_node_assigns_sequential_indices() {
        let mut graph = RuntimeGraphDesc::default();
        let a = graph.add_node(dummy_load_image());
        let b = graph.add_node(dummy_load_image());
        let c = graph.add_node(dummy_load_image());
        assert_eq!(a, RuntimeNodeIndex(0));
        assert_eq!(b, RuntimeNodeIndex(1));
        assert_eq!(c, RuntimeNodeIndex(2));
        assert_eq!(graph.nodes.len(), 3);
    }

    #[test]
    fn add_input_pin_returns_position() {
        let mut graph = RuntimeGraphDesc::default();
        assert_eq!(graph.add_input_pin("first".to_owned()), 0);
        assert_eq!(graph.add_input_pin("second".to_owned()), 1);
        assert_eq!(graph.input_pins.len(), 2);
        assert_eq!(graph.input_pins[0].label, "first");
        assert_eq!(graph.input_pins[1].label, "second");
    }
}
