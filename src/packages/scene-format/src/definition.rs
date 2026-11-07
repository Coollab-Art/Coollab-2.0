use compiler::data_graph::{DataNode, ErasedDataNode};
use runtime::operations::prelude::DataType;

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

    /// Makes an image out of nothing - what a switcher's scenes must be:
    /// generators. A modifier would apply itself to some default image rather
    /// than to the scene below, which is not what picking a scene means. See
    /// [[Image Switcher (Launchpad Node)]].
    // TODO(PinSemantic) a kind derived from the signature, not a pin scan.
    pub fn is_generator(&self) -> bool {
        self.produces_an_image()
            && !self
                .default_instance()
                .input_pins()
                .iter()
                .any(|pin| pin.data_type() == DataType::Image)
    }

    /// Blends two images by a progress - what a switcher's transition must be.
    /// Recognised by pin *name*, the project's existing convention (the ISF
    /// compiler reads the same three), until a pin carries a real role - see
    /// [[Pin Semantic]].
    pub fn is_transition(&self) -> bool {
        let pins = self.default_instance().input_pins();
        let has = |name: &str, data_type: DataType| {
            pins.iter()
                .any(|pin| pin.name() == name && pin.data_type() == data_type)
        };
        self.produces_an_image()
            && has("startImage", DataType::Image)
            && has("endImage", DataType::Image)
            && has("progress", DataType::Float)
    }

    fn produces_an_image(&self) -> bool {
        self.default_instance()
            .output_pin_specs()
            .iter()
            .any(|spec| spec.data_type == DataType::Image)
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
