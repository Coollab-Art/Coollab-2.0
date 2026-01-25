#[derive(Default, Debug, Clone, serde::Serialize)]
pub struct NodeLibrary {
    tabs: Vec<Tab>,
}

impl NodeLibrary {
    pub fn new() -> Self {
        Default::default()
    }

    pub fn add_tab(&mut self, tab: Tab) {
        self.tabs.push(tab);
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Tab {
    name: String,
    categories: Vec<Category>,
}

impl Tab {
    pub fn new(name: String) -> Self {
        Self {
            name,
            categories: vec![],
        }
    }

    pub fn add_category(&mut self, category: Category) {
        self.categories.push(category);
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Category {
    name: String,
    nodes: Vec<Node>,
}

impl Category {
    pub fn new(name: String) -> Self {
        Self {
            name,
            nodes: vec![],
        }
    }

    pub fn add_node(&mut self, node: Node) {
        self.nodes.push(node);
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Node {
    name: String,
    content: String, // TODO remove, should be a generic thing containing the parsed content of the node
}

impl Node {
    pub fn new(name: String, content: String) -> Self {
        Self { name, content }
    }
}
