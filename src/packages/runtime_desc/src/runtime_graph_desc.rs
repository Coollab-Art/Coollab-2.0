// TODO Use uuids for a mapping between descriptors and the actual objects, this way the compiler can assign the same uuid to a pipeline desc
// if it hasn't changed between the old and new render graph, and so the runtime will know it doesn't need to regenerate the pipeline
// TODO several instances of the same scene should share the render pipelines (though that might be a pretty small optimization)
use crate::prelude::*;
use variables::prelude::{NamedVariable, VariableId};

/// Describes an external input pin that the graph expects to receive from its parent.
#[derive(Debug, Clone)]
pub struct InputPinDesc {
    pub label: String,
}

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
