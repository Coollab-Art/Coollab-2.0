#[derive(Default, Debug, Clone)]
pub struct NodesLibrary {
    pub generators: Vec<Tab>,
    pub post_process: Vec<Tab>,
}

#[derive(Debug, Clone)]
pub struct Tab {
    pub name: String,
    pub categories: Vec<Category>,
}

#[derive(Debug, Clone)]
pub struct Category {
    pub name: String,
    pub nodes: Vec<Node>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub name: String,
    /// The raw file content (JSON metadata block + GLSL code). Needed for compilation.
    pub content: String,
    pub meta: crate::isf::Meta,
    /// The GLSL code portion of the ISF file (everything after the JSON metadata block).
    pub code: String,
    /// True if this ISF declares an "inputImage" input (i.e. it's a post-processing effect).
    pub is_post_process: bool,
}

pub struct NodePath {
    pub tab: String,
    pub category: String,
    pub node: String,
}

impl NodesLibrary {
    pub fn add_or_replace_node(
        &mut self,
        path: &NodePath,
        content: String,
    ) -> crate::error::Result<()> {
        // Remove from both lists first (in case it switched from generator to post-process)
        remove_node_from_tabs(&mut self.generators, path);
        remove_node_from_tabs(&mut self.post_process, path);

        let node = Node::new(path.node.clone(), content)?;
        let tabs = if node.is_post_process {
            &mut self.post_process
        } else {
            &mut self.generators
        };
        get_or_create_tab_mut(tabs, &path.tab)
            .get_or_create_category_mut(&path.category)
            .add_or_replace_node(node);
        Ok(())
    }

    pub fn remove_node(&mut self, path: &NodePath) {
        remove_node_from_tabs(&mut self.generators, path);
        remove_node_from_tabs(&mut self.post_process, path);
    }
}

fn get_or_create_tab_mut<'a>(tabs: &'a mut Vec<Tab>, tab_name: &str) -> &'a mut Tab {
    if let Some(pos) = tabs.iter().position(|tab| tab.name == tab_name) {
        &mut tabs[pos]
    } else {
        tabs.push(Tab::new(tab_name.into()));
        tabs.sort_by(|a, b| a.name.cmp(&b.name));
        // TODO add a "priority" to tabs and sort according to that
        tabs.last_mut().unwrap() // unwrap() is safe since we just pushed one item
    }
}

fn remove_node_from_tabs(tabs: &mut Vec<Tab>, path: &NodePath) {
    for tab in tabs.iter_mut() {
        if tab.name == path.tab {
            for category in &mut tab.categories {
                if category.name == path.category {
                    category.remove_node(&path.node);
                }
            }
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

    fn add_or_replace_node(&mut self, node: Node) {
        if let Some(pos) = self.nodes.iter().position(|n| n.name == node.name) {
            self.nodes[pos] = node;
        } else {
            self.nodes.push(node);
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
    pub fn new(name: String, content: String) -> crate::error::Result<Self> {
        let isf = crate::isf::parse_isf(&content)?;
        let code = isf.code.to_owned();
        let meta = isf.meta;
        let is_post_process = meta.INPUTS.iter().any(|input| {
            input.NAME == "inputImage"
                && matches!(input.metadata, crate::isf::Metadata::Image {})
        });
        // `isf` is now fully destructured, releasing the borrow on `content`.
        Ok(Self {
            name,
            content,
            meta,
            code,
            is_post_process,
        })
    }
}
