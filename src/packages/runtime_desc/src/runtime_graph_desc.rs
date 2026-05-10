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
