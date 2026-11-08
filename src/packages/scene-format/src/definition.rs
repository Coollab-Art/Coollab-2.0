use compiler::data_graph::{DataNode, ErasedDataNode};

/// What a node runs: an instance of a scene with nothing authored on it, which
/// placing the scene clones. Where it comes from - a library, a project - is
/// its holder's business.
///
/// It holds a **prototype**: a ready-built `DataNode`, not the file it was
/// read from, so nothing downstream of a format knows what an ISF is. A
/// definition answers no questions about pins: pins belong to a *node*, and a
/// node's set of them can depend on what the user authored on it, so the only
/// thing that can answer is the instance - [`Self::default_instance`] before
/// one exists. See `181-Pins Belong to the Node.md` and
/// `179-Nodes Library Prototypes.md`.
#[derive(Debug, Clone)]
pub struct NodeDefinition {
    /// What the nodes running it are called.
    pub name: String,
    /// Private: a caller that reached past `DataNode` into the concrete type
    /// would be back to knowing what an ISF is.
    prototype: Box<dyn ErasedDataNode>,
}

impl NodeDefinition {
    pub fn new(name: impl Into<String>, prototype: Box<dyn ErasedDataNode>) -> Self {
        Self {
            name: name.into(),
            prototype,
        }
    }

    /// An instance with nothing authored on it - **the only thing here that
    /// has pins**, and so the answer to every question asked *before* a node
    /// exists: what the menus filter by, where a wire dropped on a menu entry
    /// would land. A node the user has placed answers for itself, since its
    /// pins can depend on what was authored on it.
    ///
    /// It is the prototype because instantiating with nothing authored does
    /// nothing but clone and label it, which
    /// `the_prototype_is_the_default_instance` holds it to.
    pub fn default_instance(&self) -> &dyn DataNode {
        self.prototype.as_ref()
    }

    /// A fresh node for a graph. `instance_label` distinguishes it from the
    /// other instances of the same definition - it becomes the variable-ID
    /// scope, so two nodes sharing one produce colliding variable IDs; see
    /// [[Node Identity]].
    pub fn instantiate(&self, instance_label: impl Into<String>) -> Box<dyn ErasedDataNode> {
        let mut node = self.prototype.clone();
        node.set_label(instance_label.into());
        node
    }
}
