use compiler::isf::{Meta, Metadata, parse_isf};

/// Hierarchical catalog of all node definitions discovered on disk
/// (Tab -> Category -> Node), split into "generators" (no `inputImage`) and
/// "post_process" (has `inputImage`). Hot-reloaded by the editor as files
/// change. Look up a definition with `find(NodeDefinitionId)`.
#[derive(Default, Debug, Clone)]
pub struct NodesLibrary {
    pub generators: Vec<Tab>,
    pub post_process: Vec<Tab>,
    /// Bumped by every change to the library, so a consumer can tell a
    /// reload happened by comparing two values rather than being told.
    revision: u64,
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
    pub meta: Meta,
    /// The GLSL code portion of the ISF file (everything after the JSON metadata block).
    pub code: String,
    /// True if this ISF declares an "inputImage" input (i.e. it's a post-processing effect).
    pub is_post_process: bool,
}

/// Stable identifier for a node definition in the library.
/// Used to look up the `Node` definition from instance-side code (e.g. a node placed in
/// a graph) without holding a reference or index that would go stale when the library
/// is mutated (hot-reload, add/remove).
#[derive(Debug, Clone, Hash, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct NodeDefinitionId {
    pub tab: String,
    pub category: String,
    pub name: String,
}

impl NodeDefinitionId {
    /// Expects the layout `<root>/<tab>/<category>/<name>`.
    pub fn from_path(
        path: &std::path::Path,
        nodes_root_path: &std::path::Path,
    ) -> utils::Result<Self> {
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

pub fn read_node_content(path: &std::path::Path) -> utils::Result<String> {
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
    ) -> utils::Result<()> {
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
        self.revision += 1;
        Ok(())
    }

    pub fn remove_node(&mut self, id: &NodeDefinitionId) {
        remove_node_from_tabs(&mut self.generators, id);
        remove_node_from_tabs(&mut self.post_process, id);
        self.revision += 1;
    }

    /// Changes whenever a node is added, replaced or removed.
    pub fn revision(&self) -> u64 {
        self.revision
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
    pub fn new(name: String, content: String) -> utils::Result<Self> {
        let isf = parse_isf(&content)?;
        let code = isf.code.to_owned();
        let meta = isf.meta;
        let is_post_process = meta.INPUTS.iter().any(|input| {
            input.NAME == "inputImage" && matches!(input.metadata, Metadata::Image {})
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const GENERATOR_ISF: &str = r#"/*
{
  "DESCRIPTION": "test",
  "CATEGORIES": [],
  "INPUTS": []
}
*/
void main() { gl_FragColor = vec4(1.0); }
"#;

    const POST_PROCESS_ISF: &str = r#"/*
{
  "DESCRIPTION": "modifier",
  "CATEGORIES": [],
  "INPUTS": [
    { "NAME": "inputImage", "TYPE": "image" }
  ]
}
*/
void main() { gl_FragColor = vec4(0.0); }
"#;

    fn def_id(tab: &str, category: &str, name: &str) -> NodeDefinitionId {
        NodeDefinitionId {
            tab: tab.into(),
            category: category.into(),
            name: name.into(),
        }
    }

    #[test]
    fn node_classifies_generator_when_no_input_image() {
        let node = Node::new("gen".into(), GENERATOR_ISF.into()).unwrap();
        assert!(!node.is_post_process);
    }

    #[test]
    fn node_classifies_post_process_with_input_image() {
        let node = Node::new("post".into(), POST_PROCESS_ISF.into()).unwrap();
        assert!(node.is_post_process);
    }

    #[test]
    fn add_generator_lands_in_generators_tab() {
        let mut lib = NodesLibrary::default();
        let id = def_id("2D", "Test", "generator");
        lib.add_or_replace_node(&id, GENERATOR_ISF.into()).unwrap();
        assert!(lib.find(&id).is_some());
        assert_eq!(lib.generators.len(), 1);
        assert!(lib.post_process.is_empty());
    }

    #[test]
    fn add_post_process_lands_in_post_process_tab() {
        let mut lib = NodesLibrary::default();
        let id = def_id("2D", "Test", "post");
        lib.add_or_replace_node(&id, POST_PROCESS_ISF.into())
            .unwrap();
        assert!(lib.find(&id).is_some());
        assert_eq!(lib.post_process.len(), 1);
        assert!(lib.generators.is_empty());
    }

    #[test]
    fn toggling_generator_to_post_process_moves_it() {
        let mut lib = NodesLibrary::default();
        let id = def_id("2D", "Test", "node");
        lib.add_or_replace_node(&id, GENERATOR_ISF.into()).unwrap();
        assert_eq!(lib.generators[0].categories[0].nodes.len(), 1);
        // Replace with post-process content -> should switch lists.
        lib.add_or_replace_node(&id, POST_PROCESS_ISF.into())
            .unwrap();
        assert!(
            lib.generators.is_empty()
                || lib.generators[0]
                    .categories
                    .iter()
                    .all(|c| c.nodes.is_empty())
        );
        assert_eq!(lib.post_process[0].categories[0].nodes.len(), 1);
    }

    #[test]
    fn remove_node_clears_from_library() {
        let mut lib = NodesLibrary::default();
        let id = def_id("2D", "Test", "node");
        lib.add_or_replace_node(&id, GENERATOR_ISF.into()).unwrap();
        lib.remove_node(&id);
        assert!(lib.find(&id).is_none());
    }

    #[test]
    fn find_returns_none_for_unknown_id() {
        let lib = NodesLibrary::default();
        assert!(lib.find(&def_id("2D", "Test", "missing")).is_none());
    }

    #[test]
    fn add_two_nodes_in_same_category_keeps_them_sorted() {
        let mut lib = NodesLibrary::default();
        lib.add_or_replace_node(&def_id("2D", "Test", "zebra"), GENERATOR_ISF.into())
            .unwrap();
        lib.add_or_replace_node(&def_id("2D", "Test", "alpha"), GENERATOR_ISF.into())
            .unwrap();
        let names: Vec<&str> = lib.generators[0].categories[0]
            .nodes
            .iter()
            .map(|n| n.name.as_str())
            .collect();
        assert_eq!(names, vec!["alpha", "zebra"]);
    }

    #[test]
    fn definition_id_from_path_extracts_three_components() {
        let root = PathBuf::from("/tmp/nodes");
        let path = PathBuf::from("/tmp/nodes/2D/Test ISF/coco.fs");
        let id = NodeDefinitionId::from_path(&path, &root).unwrap();
        assert_eq!(id.tab, "2D");
        assert_eq!(id.category, "Test ISF");
        assert_eq!(id.name, "coco.fs");
    }

    #[test]
    fn definition_id_errors_if_path_not_under_root() {
        let root = PathBuf::from("/tmp/nodes");
        let path = PathBuf::from("/elsewhere/foo.fs");
        assert!(NodeDefinitionId::from_path(&path, &root).is_err());
    }

    #[test]
    fn definition_id_errors_if_depth_wrong() {
        let root = PathBuf::from("/tmp/nodes");
        // Only two components (tab/name) - missing category layer.
        let path = PathBuf::from("/tmp/nodes/2D/coco.fs");
        assert!(NodeDefinitionId::from_path(&path, &root).is_err());
    }
}
