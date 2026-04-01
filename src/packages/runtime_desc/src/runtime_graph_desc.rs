// TODO Use uuids for a mapping between descriptors and the actual objects, this way the compiler can assign the same uuid to a pipeline desc
// if it hasn't changed between the old and new render graph, and so the runtime will know it doesn't need to regenerate the pipeline
// TODO several instances of the same scene should share the render pipelines (though that might be a pretty small optimization)
use crate::prelude::*;
use variables::prelude::{Variable, VariableId};

#[derive(Debug)]
pub struct RuntimeGraphDesc {
    // pub output_node_id: RuntimeNodeId,
    pub nodes: Vec<(RuntimeNodeId, RuntimeNodeDesc)>,
    pub resources: Vec<(ResourceId, ResourceDesc)>,
    pub variables: Vec<(VariableId, Variable)>,
}

#[derive(Default)]
pub struct RuntimeGraphDescBuilder {
    nodes: Vec<(RuntimeNodeId, RuntimeNodeDesc)>,
    resources: Vec<(ResourceId, ResourceDesc)>,
    variables: Vec<(VariableId, Variable)>,
}

impl RuntimeGraphDescBuilder {
    pub fn add(&mut self, node_desc: RuntimeNodeDesc) -> RuntimeNodeId {
        let id = RuntimeNodeId::new();
        self.nodes.push((id.clone(), node_desc));
        id
    }

    pub fn add_resource(&mut self, resource_desc: ResourceDesc) -> ResourceId {
        let id = ResourceId::new();
        self.resources.push((id.clone(), resource_desc));
        id
    }

    pub fn add_variable(&mut self, id: VariableId, desc: Variable) {
        self.variables.push((id, desc));
    }

    pub fn build(self) -> RuntimeGraphDesc {
        RuntimeGraphDesc {
            nodes: self.nodes,
            resources: self.resources,
            variables: self.variables,
        }
    }
}
