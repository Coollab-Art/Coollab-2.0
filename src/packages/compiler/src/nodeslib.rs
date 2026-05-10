/// Hierarchical catalog of all node definitions discovered on disk
/// (Tab -> Category -> Node), split into "generators" (no `inputImage`) and
/// "post_process" (has `inputImage`). Hot-reloaded by the editor as files
/// change. Look up a definition with `find(NodeDefinitionId)`.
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

/// Stable identifier for a node definition in the library.
/// Used to look up the `Node` definition from instance-side code (e.g. a node placed in
/// a graph) without holding a reference or index that would go stale when the library
/// is mutated (hot-reload, add/remove).
#[derive(Debug, Clone, Hash, PartialEq, Eq)]
pub struct NodeDefinitionId {
    pub tab: String,
    pub category: String,
    pub name: String,
}

impl NodeDefinitionId {
    /// Derive a `NodeDefinitionId` from a node file path relative to the nodes-root folder.
    /// Expects the layout `<root>/<tab>/<category>/<name>`.
    pub fn from_path(
        path: &std::path::Path,
        nodes_root_path: &std::path::Path,
    ) -> crate::error::Result<Self> {
        let relative = path.strip_prefix(nodes_root_path).map_err(|_| {
            format!(
                "Node path '{}' is not inside nodes root '{}'",
                path.display(),
                nodes_root_path.display()
            )
        })?;
        let components: Vec<&str> = relative
            .components()
            .map(|c| c.as_os_str().to_str().unwrap_or(""))
            .collect();
        if components.len() != 3 {
            return Err(format!(
                "Expected node path '<tab>/<category>/<name>', got '{}'",
                relative.display()
            )
            .into());
        }
        Ok(NodeDefinitionId {
            tab: components[0].into(),
            category: components[1].into(),
            name: components[2].into(), // TODO(Compiler) do we need to remove the extension?
        })
    }
}

/// Read the raw content of a node file (ISF source).
pub fn read_node_content(path: &std::path::Path) -> crate::error::Result<String> {
    std::fs::read_to_string(path).map_err(|err| err.into())
}

impl NodesLibrary {
    /// Parse `content` as ISF and insert/update the node at `id`. If the node
    /// already existed in either tab list it is removed first (so toggling
    /// between generator/post-process flips the location automatically). Used
    /// by hot-reload on every file change.
    pub fn add_or_replace_node(
        &mut self,
        id: &NodeDefinitionId,
        content: String,
    ) -> crate::error::Result<()> {
        // Remove from both lists first (in case it switched from generator to post-process)
        remove_node_from_tabs(&mut self.generators, id);
        remove_node_from_tabs(&mut self.post_process, id);

        let node = Node::new(id.name.clone(), content)?;
        let tabs = if node.is_post_process {
            &mut self.post_process
        } else {
            &mut self.generators
        };
        get_or_create_tab_mut(tabs, &id.tab)
            .get_or_create_category_mut(&id.category)
            .add_or_replace_node(node);
        Ok(())
    }

    pub fn remove_node(&mut self, id: &NodeDefinitionId) {
        remove_node_from_tabs(&mut self.generators, id);
        remove_node_from_tabs(&mut self.post_process, id);
    }

    /// Resolve a `NodeDefinitionId` to its `Node` definition, searching both
    /// generator and post-process tabs. Returns `None` if no node matches
    /// (e.g. the library was hot-reloaded and the node was removed/renamed).
    pub fn find(&self, id: &NodeDefinitionId) -> Option<&Node> {
        find_node_in_tabs(&self.generators, id)
            .or_else(|| find_node_in_tabs(&self.post_process, id))
    }
}

fn get_or_create_tab_mut<'a>(tabs: &'a mut Vec<Tab>, tab_name: &str) -> &'a mut Tab {
    if let Some(pos) = tabs.iter().position(|tab| tab.name == tab_name) {
        &mut tabs[pos]
    } else {
        tabs.push(Tab::new(tab_name.into()));
        tabs.sort_by(|a, b| a.name.cmp(&b.name));
        // TODO(Compiler) add a "priority" to tabs and sort according to that
        tabs.last_mut().unwrap() // unwrap() is safe since we just pushed one item
    }
}

fn remove_node_from_tabs(tabs: &mut [Tab], id: &NodeDefinitionId) {
    for tab in tabs.iter_mut() {
        if tab.name == id.tab {
            for category in &mut tab.categories {
                if category.name == id.category {
                    category.remove_node(&id.name);
                }
            }
        }
    }
}

fn find_node_in_tabs<'a>(tabs: &'a [Tab], id: &NodeDefinitionId) -> Option<&'a Node> {
    tabs.iter()
        .find(|tab| tab.name == id.tab)?
        .categories
        .iter()
        .find(|category| category.name == id.category)?
        .nodes
        .iter()
        .find(|node| node.name == id.name)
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
            // TODO(Compiler) add a "priority" to categories and sort according to that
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
            // TODO(Compiler) add a "priority" to nodes and sort according to that?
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
            input.NAME == "inputImage" && matches!(input.metadata, crate::isf::Metadata::Image {})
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
