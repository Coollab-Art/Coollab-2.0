use crate::{Graph, NodeContent, NodeIdentifier, Wire};
use std::collections::BTreeSet;

/// What is selected: nodes and wires alike, so one Delete removes both.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection<I> {
    pub nodes: BTreeSet<I>,
    pub wires: BTreeSet<Wire<I>>,
}

// By hand: a derive would demand `I: Default`, which an id has no reason to be.
impl<I> Default for Selection<I> {
    fn default() -> Self {
        Self {
            nodes: BTreeSet::new(),
            wires: BTreeSet::new(),
        }
    }
}

impl<I: NodeIdentifier> Selection<I> {
    /// These nodes and no wire.
    pub fn of_nodes(nodes: impl IntoIterator<Item = I>) -> Self {
        Self {
            nodes: nodes.into_iter().collect(),
            wires: BTreeSet::new(),
        }
    }

    /// This wire alone.
    pub fn of_wire(wire: Wire<I>) -> Self {
        Self {
            nodes: BTreeSet::new(),
            wires: BTreeSet::from([wire]),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.wires.is_empty()
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn contains_node(&self, id: I) -> bool {
        self.nodes.contains(&id)
    }

    pub fn contains_wire(&self, wire: Wire<I>) -> bool {
        self.wires.contains(&wire)
    }

    pub fn toggle_node(&mut self, id: I) {
        if !self.nodes.remove(&id) {
            self.nodes.insert(id);
        }
    }

    pub fn toggle_wire(&mut self, wire: Wire<I>) {
        if !self.wires.remove(&wire) {
            self.wires.insert(wire);
        }
    }

    pub fn extend(&mut self, other: &Selection<I>) {
        self.nodes.extend(other.nodes.iter().copied());
        self.wires.extend(other.wires.iter().copied());
    }

    /// Drops what the graph no longer holds, and what `content` hides: a node hidden since it
    /// was selected, a wire touching one.
    pub(super) fn retain_shown<N, C: NodeContent<Node = N, Id = I>>(
        &mut self,
        graph: &Graph<N, I>,
        content: &mut C,
    ) {
        let mut is_shown =
            |id: I| (graph.node(id)).is_some_and(|node| content.is_shown(id, &node.payload));
        self.nodes.retain(|id| is_shown(*id));
        self.wires.retain(|wire| {
            graph.wires().contains(wire) && is_shown(wire.from.node) && is_shown(wire.to.node)
        });
    }
}
