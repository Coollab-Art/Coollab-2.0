use compiler::data_graph::{DataGraph, ErasedDataNode};
use std::collections::HashSet;

pub fn dump_graph(
    root_node: &dyn ErasedDataNode,
    max_depth: usize,
    ignore_list: &[String],
) -> String {
    let mut dumper = Dumper {
        out: String::from("---\nconfig:\n  layout: elk\n---\nflowchart LR\n"),
        max_depth,
        ignore_list,
        seen_edges: HashSet::new(),
    };
    dumper
        .out
        .push_str("    classDef collapsed fill:#EECCFF;\n");

    if let Some(data_graph) = root_node.as_any().downcast_ref::<DataGraph>() {
        dumper.dump_data_graph(data_graph, "root", 0, "    ", true /* is_top_level */);
    } else {
        // If the root is not a DataGraph, just show it
        let name = variant_name(root_node);
        dumper
            .out
            .push_str(&format!("    root[\"`**{name}**`\"]\n"));
    }
    dumper.out
}

/// The mermaid text being built, plus the settings and dedup state every level
/// of the recursion shares.
struct Dumper<'a> {
    out: String,
    max_depth: usize,
    ignore_list: &'a [String],
    seen_edges: HashSet<String>,
}

impl Dumper<'_> {
    fn dump_data_graph(
        &mut self,
        graph: &DataGraph,
        graph_prefix: &str,
        current_depth: usize,
        indent: &str,
        is_top_level: bool,
    ) {
        let nodes = graph.nodes();
        let mut visible = vec![false; nodes.len()];
        let mut queue = Vec::new();

        // Start from outputs
        for (_, output) in graph.outputs() {
            queue.push(output.address.node.0);
        }

        // Compute visibility for this level
        while let Some(node_idx) = queue.pop() {
            if visible[node_idx] {
                continue;
            }

            let node = nodes[node_idx].as_ref();
            if self.ignore_list.contains(&variant_name(node)) {
                continue;
            }

            visible[node_idx] = true;

            for pin in node.input_pins() {
                if let Some(address) = pin.from() {
                    queue.push(address.node.0);
                }
            }
        }

        // Render nodes
        for (i, node) in nodes.iter().enumerate() {
            if !visible[i] {
                continue;
            }

            let node_ref = &**node;
            let variant_name = variant_name(node_ref);
            let node_id = self.node_id(graph_prefix, i, node_ref, current_depth);

            if current_depth < self.max_depth
                && let Some(subgraph) = node_ref.as_any().downcast_ref::<DataGraph>()
            {
                self.out.push_str(&format!(
                    "{indent}subgraph {node_id} [\"{variant_name}\"]\n"
                ));
                let new_indent = format!("{indent}    ");
                let new_prefix = format!("{graph_prefix}_n{i}");

                self.dump_data_graph(subgraph, &new_prefix, current_depth + 1, &new_indent, false);

                self.out.push_str(&format!("{indent}end\n"));
                continue;
            }

            // Render as a single node
            let is_collapsed_subgraph = current_depth == self.max_depth
                && node_ref.as_any().downcast_ref::<DataGraph>().is_some();
            let label_str = match node_ref.label() {
                Some(label) if !label.is_empty() => format!("\\n_{label}_"),
                _ => String::new(),
            };

            if is_collapsed_subgraph {
                self.out.push_str(&format!(
                    "{indent}{node_id}[[\"`**{variant_name}**{label_str}\\n_collapsed_`\"]]:::collapsed\n"
                ));
            } else {
                self.out.push_str(&format!(
                    "{indent}{node_id}[\"`**{variant_name}**{label_str}`\"]\n"
                ));
            }
        }

        // Render edges for this level
        for (i, node) in nodes.iter().enumerate() {
            if !visible[i] {
                continue;
            }

            let destination_id = self.node_id(graph_prefix, i, &**node, current_depth);

            for pin in node.input_pins() {
                if let Some(address) = pin.from() {
                    if !visible[address.node.0] {
                        continue;
                    }

                    let source_node = nodes[address.node.0].as_ref();
                    let source_id =
                        self.node_id(graph_prefix, address.node.0, source_node, current_depth);

                    if source_id != destination_id {
                        self.push_edge(format!(
                            "{indent}{source_id} -->|\"{}\"| {destination_id}\n",
                            pin.name()
                        ));
                    }
                }
            }
        }

        // Render graph outputs if top level
        if is_top_level {
            for (name, output) in graph.outputs() {
                if !visible[output.address.node.0] {
                    continue;
                }

                let source_node = nodes[output.address.node.0].as_ref();
                let source_id = self.node_id(
                    graph_prefix,
                    output.address.node.0,
                    source_node,
                    current_depth,
                );

                self.push_edge(format!(
                    "{indent}{source_id} -->|\"{name}\"| graph_output[\"GRAPH OUTPUT\"]\n"
                ));
            }
        }
    }

    fn node_id(
        &self,
        graph_prefix: &str,
        index: usize,
        node: &dyn ErasedDataNode,
        current_depth: usize,
    ) -> String {
        let is_subgraph =
            current_depth < self.max_depth && node.as_any().downcast_ref::<DataGraph>().is_some();
        if is_subgraph {
            format!("sg_{graph_prefix}_n{index}")
        } else {
            format!("{graph_prefix}_n{index}")
        }
    }

    /// The same edge can be reached from several places; mermaid would draw each
    /// one, so only the first wins.
    fn push_edge(&mut self, edge: String) {
        if self.seen_edges.insert(edge.clone()) {
            self.out.push_str(&edge);
        }
    }
}

/// The node's type name without its `Dtn` prefix - what `--graph-ignore` matches
/// against, so the CLI takes `Constant` rather than `DtnConstant`.
fn variant_name(node: &dyn ErasedDataNode) -> String {
    let debug_str = format!("{node:?}");
    let name = debug_str
        .split_once(['(', '{', ' '])
        .unwrap_or((&debug_str, ""))
        .0
        .trim();
    name.strip_prefix("Dtn").unwrap_or(name).to_string()
}
