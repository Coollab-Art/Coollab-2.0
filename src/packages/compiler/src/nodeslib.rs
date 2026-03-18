#[derive(Default, Debug, Clone, serde::Serialize)]
pub struct NodesLibrary {
    pub tabs: Vec<Tab>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Tab {
    pub name: String,
    pub categories: Vec<Category>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Category {
    pub name: String,
    pub nodes: Vec<Node>,
}

#[derive(Debug, Clone, serde::Serialize, PartialEq)]
pub struct Node {
    pub name: String,
    pub content: String, // TODO remove, should be a generic thing containing the parsed content of the node
}

pub struct NodePath {
    pub tab: String,
    pub category: String,
    pub node: String,
}

impl NodesLibrary {
    pub fn add_or_replace_node(&mut self, path: &NodePath, content: String) {
        self.get_or_create_tab_mut(&path.tab)
            .get_or_create_category_mut(&path.category)
            .add_or_replace_node(&path.node, content);
    }

    pub fn remove_node(&mut self, path: &NodePath) {
        self.get_or_create_tab_mut(&path.tab)
            .get_or_create_category_mut(&path.category)
            .remove_node(&path.node);
    }

    fn get_or_create_tab_mut(&mut self, tab_name: &str) -> &mut Tab {
        if let Some(pos) = self.tabs.iter().position(|tab| tab.name == tab_name) {
            &mut self.tabs[pos]
        } else {
            self.tabs.push(Tab::new(tab_name.into()));
            self.tabs.sort_by(|a, b| a.name.cmp(&b.name));
            // TODO add a "priority" to tabs and sort according to that
            self.tabs.last_mut().unwrap() // unwrap() is safe since we just pushed one item
        }
    }
}

impl Tab {
    pub fn new(name: String) -> Self {
        Self {
            name,
            categories: vec![],
        }
    }

    fn get_or_create_category_mut(&mut self, category_name: &str) -> &mut Category {
        if let Some(pos) = self
            .categories
            .iter()
            .position(|category| category.name == category_name)
        {
            &mut self.categories[pos]
        } else {
            self.categories.push(Category::new(category_name.into()));
            self.categories.sort_by(|a, b| a.name.cmp(&b.name));
            // TODO add a "priority" to categories and sort according to that
            self.categories.last_mut().unwrap() // unwrap() is safe since we just pushed one item
        }
    }
}

impl Category {
    pub fn new(name: String) -> Self {
        Self {
            name,
            nodes: vec![],
        }
    }

    fn add_or_replace_node(&mut self, node_name: &str, node_content: String) {
        if let Some(pos) = self.nodes.iter().position(|node| node.name == node_name) {
            self.nodes[pos].content = node_content;
        } else {
            self.nodes.push(Node::new(node_name.into(), node_content));
            self.nodes.sort_by(|a, b| a.name.cmp(&b.name));
            // TODO add a "priority" to nodes and sort according to that?
        }
    }

    fn remove_node(&mut self, node_name: &str) {
        if let Some(pos) = self.nodes.iter().position(|node| node.name == node_name) {
            self.nodes.remove(pos);
        }
    }
}

impl Node {
    pub fn new(name: String, content: String) -> Self {
        Self { name, content }
    }
}
