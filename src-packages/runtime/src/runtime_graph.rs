use crate::prelude::*;
use crate::{
    gpu::rtn_fullscreen_shader::RtnFullscreenShader, gpu::rtn_uniform_buffer::RtnUniformBuffer,
    rtn_load_image::RtnLoadImage, rtn_transparent::RtnTransparent, runtime_node::RuntimeNode,
};
use petgraph::graph::{DiGraph, NodeIndex};

// TODO make a folder with all the RuntimeGraph stuff, and keep image_exporter and Output out of it

#[derive(Debug)]
pub struct RuntimeGraph {
    graph: DiGraph<Box<dyn RuntimeNode>, ()>,
    // TODO consider if we can avoid this indirection, e.g. by using RuntimeNodeId as the petgraph node weight key (is it possible ? would it cause performance problems?)
    id_to_index: HashMap<RuntimeNodeId, NodeIndex>,
    /// Precomputed topological execution order (dependencies come first).
    execution_order: Vec<NodeIndex>,
}

impl RuntimeGraph {
    pub fn new(wgpu: &WgpuContext, desc: &RuntimeGraphDesc) -> Result<Self> {
        let mut graph = DiGraph::new();
        let mut id_to_index = HashMap::new();

        // 1. Add all nodes
        for (id, node_desc) in &desc.nodes {
            let node: Box<dyn RuntimeNode> = match node_desc {
                RuntimeNodeDesc::FullscreenShader(fullscreen_shader_desc) => {
                    Box::new(RtnFullscreenShader::new(wgpu, fullscreen_shader_desc)?)
                }
                RuntimeNodeDesc::LoadImage(load_image_desc) => {
                    Box::new(RtnLoadImage::new(load_image_desc))
                }
                RuntimeNodeDesc::Transparent(transparent_desc) => {
                    Box::new(RtnTransparent::new(transparent_desc))
                }
                RuntimeNodeDesc::UniformBuffer(uniform_buffer_desc) => {
                    Box::new(RtnUniformBuffer::new(uniform_buffer_desc)?)
                }
            };
            let idx = graph.add_node(node);
            id_to_index.insert(id.clone(), idx);
        }

        // 2. Add dependency edges (from dependency -> dependent)
        for (id, node_desc) in &desc.nodes {
            let to_idx = id_to_index[id];
            for dep_id in node_desc.nodes_we_depend_on() {
                let from_idx = *id_to_index
                    .get(&dep_id)
                    .ok_or_else(|| format!("Node {dep_id:?} referenced but not found in graph"))?;
                graph.add_edge(from_idx, to_idx, ());
            }
        }

        // 3. Topological sort (also detects cycles)
        let execution_order = petgraph::algo::toposort(&graph, None)
            .map_err(|cycle| format!("Cycle detected in RuntimeGraph: {:?}", cycle))?;

        Ok(Self {
            graph,
            id_to_index,
            execution_order,
        })
    }

    pub fn node(&self, idx: NodeIndex) -> &dyn RuntimeNode {
        self.graph[idx].as_ref()
    }

    pub fn execution_order(&self) -> &[NodeIndex] {
        &self.execution_order
    }

    pub fn index_of(&self, id: &RuntimeNodeId) -> Option<NodeIndex> {
        self.id_to_index.get(id).copied()
    }

    pub fn id_to_index_map(&self) -> &HashMap<RuntimeNodeId, NodeIndex> {
        &self.id_to_index
    }

    /// Returns an iterator over the NodeIndex of all direct dependencies of the given node.
    pub fn dependencies(&self, idx: NodeIndex) -> impl Iterator<Item = NodeIndex> + '_ {
        self.graph
            .neighbors_directed(idx, petgraph::Direction::Incoming)
    }

    /// Split borrow: returns a mutable reference to a node AND an immutable reference
    /// to the id_to_index map. These are disjoint fields, so both can be borrowed simultaneously.
    /// Used by the runtime update loop which needs `&mut node` for execute() and `&id_to_index` for ExecutionContext.
    pub fn node_mut_with_id_map(
        &mut self,
        idx: NodeIndex,
    ) -> (&mut dyn RuntimeNode, &HashMap<RuntimeNodeId, NodeIndex>) {
        (&mut *self.graph[idx], &self.id_to_index)
    }
}
