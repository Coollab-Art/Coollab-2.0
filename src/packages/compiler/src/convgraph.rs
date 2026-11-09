// TODO(Compiler) WIP module - color-space conversion graph (no callers yet, kept for upcoming work).

#![expect(dead_code, reason = "WIP module with no callers yet")]

use petgraph::algo::astar;
use petgraph::dot::{Config, Dot};
use petgraph::prelude::*;
use std::collections::HashMap;
use utils::{OptionExt, Result};

#[derive(Clone, Debug, PartialEq)]
pub struct ColorSpace {
    name: String,
}

// struct Conversion {
//     implementation: String,
// }

#[derive(Default)]
pub struct Manager<Conversion> {
    // TODO(Compiler) should use a stable graph, this would allow to hand out references to the elements (?) instead of copies
    graph: Graph<ColorSpace, Conversion, petgraph::Directed>,
    node_indices: HashMap<String, NodeIndex>,
}

impl<Conversion> Manager<Conversion>
where
    Conversion: Clone + std::fmt::Debug,
{
    fn find_node_idx(&self, name: String) -> Option<NodeIndex> {
        self.node_indices.get(&name).copied()
    }

    /// The conversions from `from` to `to`, `None` when no path exists.
    pub fn find_conversion(&self, from: String, to: String) -> Result<Option<Vec<Conversion>>> {
        let (Some(from_idx), Some(to_idx)) = (self.find_node_idx(from), self.find_node_idx(to))
        else {
            return Ok(None);
        };

        let Some((_, node_indices)) = astar(
            &self.graph,
            from_idx,
            |idx| idx == to_idx,
            |_| 1,
            |_| 0, // (0 = Dijkstra)
        ) else {
            return Ok(None);
        };

        let mut edges = vec![];

        for step in node_indices.windows(2) {
            // The path was found along these edges: a missing one is our bug,
            // not a missing conversion.
            let edge = self
                .graph
                .find_edge(step[0], step[1])
                .internal_context("the path's edge is missing")?;
            edges.push(
                self.graph
                    .edge_weight(edge)
                    .internal_context("the path's edge is missing")?
                    .clone(),
            );
        }

        Ok(Some(edges))
    }

    pub fn add_conversion(&mut self, from: String, to: String, conversion: Conversion) {
        let idx_from = self.add_space_ifn(from);
        let idx_to = self.add_space_ifn(to);

        self.graph.add_edge(idx_from, idx_to, conversion);
    }

    pub fn get_graphviz(&self) -> String {
        format!(
            "{:?}",
            Dot::with_config(&self.graph, &[Config::EdgeNoLabel])
        )
    }

    fn add_space_ifn(&mut self, name: String) -> NodeIndex {
        self.find_node_idx(name.clone()).unwrap_or_else(|| {
            let index = self.graph.add_node(ColorSpace { name: name.clone() });
            self.node_indices.insert(name, index);
            index
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nodes_are_only_inserted_once() {
        let mut manager = Manager::<()>::default();
        manager.add_conversion("1".into(), "2".into(), ());
        manager.add_conversion("1".into(), "3".into(), ());
        assert_eq!(manager.graph.node_count(), 3);
    }

    #[test]
    fn test_color_spaces() {
        let mut manager = Manager::default();
        manager.add_conversion(
            "XYZ".to_owned(),
            "LinearRGB".to_owned(),
            "xyz_to_linear".to_owned(),
        );
        manager.add_conversion(
            "LinearRGB".to_owned(),
            "XYZ".to_owned(),
            "linear_to_xyz".to_owned(),
        );
        manager.add_conversion(
            "sRGB".to_owned(),
            "LinearRGB".to_owned(),
            "srgb_to_linear".to_owned(),
        );
        manager.add_conversion(
            "LinearRGB".to_owned(),
            "sRGB".to_owned(),
            "linear_to_srgb".to_owned(),
        );
        manager.add_conversion("HSL".to_owned(), "XYZ".to_owned(), "hsl_to_xyz".to_owned());
        manager.add_conversion(
            "Float".to_owned(),
            "XYZ".to_owned(),
            "hsl_to_xyz".to_owned(),
        );
        manager.add_conversion(
            "HSV".to_owned(),
            "LinearRGB".to_owned(),
            "hsv_to_linear".to_owned(),
        );
        assert_eq!(
            manager
                .find_conversion("HSV".to_owned(), "sRGB".to_owned())
                .unwrap(),
            Some(vec![
                "hsv_to_linear".to_owned(),
                "linear_to_srgb".to_owned()
            ])
        );
        assert_eq!(
            manager
                .find_conversion("HSL".to_owned(), "sRGB".to_owned())
                .unwrap(),
            Some(vec![
                "hsl_to_xyz".to_owned(),
                "xyz_to_linear".to_owned(),
                "linear_to_srgb".to_owned()
            ])
        );
        assert_eq!(
            manager
                .find_conversion("XYZ".to_owned(), "sRGB".to_owned())
                .unwrap(),
            Some(vec![
                "xyz_to_linear".to_owned(),
                "linear_to_srgb".to_owned()
            ])
        );
    }
}
