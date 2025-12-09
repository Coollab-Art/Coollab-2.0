#[derive(Default, Debug, serde::Serialize)]
pub struct Library {
    tabs: Vec<Tab>,
}

impl Library {
    pub fn new() -> Self {
        Default::default()
    }

    pub fn add_tab(&mut self, tab: Tab) {
        self.tabs.push(tab);
    }
}

#[derive(Debug, serde::Serialize)]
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

#[derive(Debug, serde::Serialize)]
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

#[derive(Debug, serde::Serialize)]
pub struct Node {
    name: String,
}

impl Node {
    pub fn new(name: String) -> Self {
        Self { name }
    }
}
