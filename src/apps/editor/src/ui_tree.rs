//! The UI as egui describes it to screen readers - its AccessKit tree - read
//! back so `window.ui_tree` can show it and `window.click` can find a widget
//! in it. Why clicks rather than a command per widget:
//! `187-Window Click and UI Tree.md`.

use crate::command::FrameAnswerSender;
use egui::accesskit::{Action, ActionRequest, Node, NodeId, Role, Toggled, TreeId, TreeUpdate};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use utils::Result;
use utils::user_error;

/// A `window.*` command waiting for a frame's tree.
pub enum UiTreeRequest {
    Describe(FrameAnswerSender),
    Click {
        widget: WidgetQuery,
        reply: FrameAnswerSender,
    },
}

impl UiTreeRequest {
    pub fn is_abandoned(&self) -> bool {
        self.reply().is_abandoned()
    }

    pub fn into_reply(self) -> FrameAnswerSender {
        match self {
            UiTreeRequest::Describe(reply) | UiTreeRequest::Click { reply, .. } => reply,
        }
    }

    fn reply(&self) -> &FrameAnswerSender {
        match self {
            UiTreeRequest::Describe(reply) | UiTreeRequest::Click { reply, .. } => reply,
        }
    }
}

/// Which widget to act on.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(untagged)]
pub enum WidgetQuery {
    /// The `id` `window.ui_tree` gave it, which stays the same for as long
    /// as the widget is shown.
    Id { id: String },
    /// Its text, matched exactly: a button's caption, a checkbox's label.
    Label {
        label: String,
        /// When several widgets have that text: `Button`, `CheckBox`, ...,
        /// spelled as `window.ui_tree` spells it.
        #[serde(default)]
        role: Option<String>,
    },
}

/// One frame's tree. egui sends all of it every frame, never a diff.
pub struct UiTree {
    root: NodeId,
    nodes: HashMap<NodeId, Node>,
}

impl UiTree {
    pub fn new(update: &TreeUpdate) -> Result<Self> {
        let Some(tree) = &update.tree else {
            return Err(utils::internal_error!(
                "egui sent an AccessKit update without its tree"
            ));
        };
        Ok(Self {
            root: tree.root,
            nodes: update.nodes.iter().cloned().collect(),
        })
    }

    /// The tree without the layout containers that say nothing, which are
    /// most of its nodes: what they contain moves up to the nearest node
    /// that is kept.
    pub fn describe(&self) -> Value {
        let mut root = self.describe_node(self.root);
        root.insert(
            "children".to_owned(),
            Value::Array(self.described_children(self.root)),
        );
        Value::Object(root)
    }

    fn described_children(&self, id: NodeId) -> Vec<Value> {
        let Some(node) = self.nodes.get(&id) else {
            return Vec::new();
        };
        let mut described = Vec::new();
        for &child in node.children() {
            let children = self.described_children(child);
            match self.nodes.get(&child) {
                Some(child_node) if is_worth_describing(child_node) => {
                    let mut entry = self.describe_node(child);
                    if !children.is_empty() {
                        entry.insert("children".to_owned(), Value::Array(children));
                    }
                    described.push(Value::Object(entry));
                }
                _ => described.extend(children),
            }
        }
        described
    }

    fn describe_node(&self, id: NodeId) -> Map<String, Value> {
        let mut entry = Map::new();
        entry.insert("id".to_owned(), json!(id_to_string(id)));
        let Some(node) = self.nodes.get(&id) else {
            return entry;
        };
        entry.insert("role".to_owned(), json!(role_name(node.role())));
        if let Some(label) = node.label() {
            entry.insert("label".to_owned(), json!(label));
        }
        if let Some(value) = node.value() {
            entry.insert("value".to_owned(), json!(value));
        }
        if let Some(value) = node.numeric_value() {
            entry.insert("numeric_value".to_owned(), json!(value));
        }
        if let Some(toggled) = node.toggled() {
            entry.insert(
                "toggled".to_owned(),
                match toggled {
                    Toggled::True => json!(true),
                    Toggled::False => json!(false),
                    Toggled::Mixed => json!("mixed"),
                },
            );
        }
        if node.is_disabled() {
            entry.insert("disabled".to_owned(), json!(true));
        }
        if node.supports_action(Action::Click) {
            entry.insert("clickable".to_owned(), json!(true));
        }
        if let Some(bounds) = node.bounds() {
            entry.insert(
                "bounds".to_owned(),
                json!([
                    bounds.x0.round(),
                    bounds.y0.round(),
                    bounds.x1.round(),
                    bounds.y1.round()
                ]),
            );
        }
        entry
    }

    /// The click `widget` asks for. Errors when it matches no clickable
    /// widget or several, listing what it could have meant.
    pub fn click_request(&self, widget: &WidgetQuery) -> Result<ActionRequest> {
        let target_node = match widget {
            WidgetQuery::Id { id } => self.clickable_by_id(id)?,
            WidgetQuery::Label { label, role } => {
                self.clickable_by_label(label, role.as_deref())?
            }
        };
        Ok(ActionRequest {
            action: Action::Click,
            target_tree: TreeId::ROOT,
            target_node,
            data: None,
        })
    }

    fn clickable_by_id(&self, id: &str) -> Result<NodeId> {
        let Some((node_id, node)) = id
            .parse()
            .ok()
            .map(NodeId)
            .and_then(|node_id| Some((node_id, self.nodes.get(&node_id)?)))
        else {
            return Err(user_error!(
                "no widget with id {id} is shown - ids come from `window.ui_tree`"
            ));
        };
        if !node.supports_action(Action::Click) {
            return Err(user_error!(
                "{} cannot be clicked",
                self.summary(node_id, node)
            ));
        }
        Ok(node_id)
    }

    fn clickable_by_label(&self, label: &str, role: Option<&str>) -> Result<NodeId> {
        let matches: Vec<(NodeId, &Node)> = self
            .nodes
            .iter()
            .filter(|(_, node)| text(node) == Some(label))
            .filter(|(_, node)| {
                role.is_none_or(|role| role_name(node.role()).eq_ignore_ascii_case(role))
            })
            .map(|(&id, node)| (id, node))
            .collect();
        let clickable: Vec<(NodeId, &Node)> = matches
            .iter()
            .copied()
            .filter(|(_, node)| node.supports_action(Action::Click))
            .collect();
        match (clickable.as_slice(), matches.as_slice()) {
            ([(id, _)], _) => Ok(*id),
            ([], []) => Err(user_error!("no widget labelled \"{label}\" is shown")
                .fix("`window.ui_tree` lists what is")),
            ([], [(id, node), ..]) => {
                Err(user_error!("{} cannot be clicked", self.summary(*id, node)))
            }
            (several, _) => Err(user_error!(
                "{} clickable widgets are labelled \"{label}\" - pass the `id` of the one you mean: {}",
                several.len(),
                several
                    .iter()
                    .map(|(id, node)| self.summary(*id, node))
                    .collect::<Vec<_>>()
                    .join("; ")
            )),
        }
    }

    /// `Button "Close" (id 123) in "Settings"`: enough to tell two
    /// same-labelled widgets apart.
    fn summary(&self, id: NodeId, node: &Node) -> String {
        let mut summary = format!(
            "{} \"{}\" (id {})",
            role_name(node.role()),
            text(node).unwrap_or_default(),
            id_to_string(id)
        );
        let ancestors = self.labelled_ancestors(id);
        if !ancestors.is_empty() {
            summary.push_str(&format!(" in \"{}\"", ancestors.join(" > ")));
        }
        summary
    }

    /// The text of every ancestor that has one, outermost first.
    fn labelled_ancestors(&self, id: NodeId) -> Vec<&str> {
        let parents: HashMap<NodeId, (NodeId, &Node)> = self
            .nodes
            .iter()
            .flat_map(|(&parent, node)| {
                node.children()
                    .iter()
                    .map(move |&child| (child, (parent, node)))
            })
            .collect();
        let mut ancestors = Vec::new();
        let mut current = id;
        while let Some(&(parent, node)) = parents.get(&current) {
            if let Some(text) = text(node) {
                ancestors.push(text);
            }
            current = parent;
        }
        ancestors.reverse();
        ancestors
    }
}

/// What a widget says: its label, or for a text label, its value - where
/// egui puts a label's text.
fn text(node: &Node) -> Option<&str> {
    match node.role() {
        Role::Label => node.value(),
        _ => node.label(),
    }
}

/// Kept unless it is a container with nothing to say, or a run of the text
/// its parent already says.
fn is_worth_describing(node: &Node) -> bool {
    if node.role() == Role::TextRun {
        return false;
    }
    text(node).is_some()
        || node.value().is_some()
        || node.numeric_value().is_some()
        || node.toggled().is_some()
        || !matches!(node.role(), Role::Unknown | Role::GenericContainer)
}

fn role_name(role: Role) -> String {
    format!("{role:?}")
}

/// A string, since the ids are hashes that do not fit in a JSON number
/// without losing digits.
fn id_to_string(id: NodeId) -> String {
    id.0.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window holding, through an unlabelled container, two "Close"
    /// buttons and a "Debug" button next to a "Debug" label.
    fn tree() -> UiTree {
        let button = |label: &str| {
            let mut node = Node::new(Role::Button);
            node.set_label(label);
            node.add_action(Action::Click);
            node
        };
        let mut window = Node::new(Role::Window);
        window.set_label("Settings");
        window.set_children(vec![NodeId(2)]);
        let mut container = Node::new(Role::GenericContainer);
        container.set_children(vec![NodeId(3), NodeId(4), NodeId(5), NodeId(6)]);
        let mut label = Node::new(Role::Label);
        label.set_value("Debug");
        UiTree::new(&TreeUpdate {
            nodes: vec![
                (NodeId(1), window),
                (NodeId(2), container),
                (NodeId(3), button("Close")),
                (NodeId(4), button("Close")),
                (NodeId(5), button("Debug")),
                (NodeId(6), label),
            ],
            tree: Some(egui::accesskit::TreeInfo::new(NodeId(1))),
            tree_id: TreeId::ROOT,
            focus: NodeId(1),
        })
        .unwrap()
    }

    #[test]
    fn describing_lifts_widgets_out_of_containers_that_say_nothing() {
        let description = tree().describe();
        let children = description["children"].as_array().unwrap();
        assert_eq!(children.len(), 4);
        assert!(
            children
                .iter()
                .all(|child| child["role"] != "GenericContainer")
        );
    }

    #[test]
    fn a_label_matching_a_button_and_a_text_clicks_the_button() {
        let request = tree()
            .click_request(&WidgetQuery::Label {
                label: "Debug".to_owned(),
                role: None,
            })
            .unwrap();
        assert_eq!(request.target_node, NodeId(5));
    }

    #[test]
    fn a_label_shared_by_two_clickable_widgets_is_refused_until_an_id_picks_one() {
        let tree = tree();
        let by_label = WidgetQuery::Label {
            label: "Close".to_owned(),
            role: Some("button".to_owned()),
        };
        assert!(tree.click_request(&by_label).is_err());
        let by_id = WidgetQuery::Id { id: "4".to_owned() };
        assert_eq!(tree.click_request(&by_id).unwrap().target_node, NodeId(4));
    }

    #[test]
    fn a_widget_that_cannot_be_clicked_is_refused() {
        let tree = tree();
        assert!(
            tree.click_request(&WidgetQuery::Id { id: "6".to_owned() })
                .is_err()
        );
        assert!(
            tree.click_request(&WidgetQuery::Label {
                label: "Debug".to_owned(),
                role: Some("Label".to_owned()),
            })
            .is_err()
        );
    }
}
