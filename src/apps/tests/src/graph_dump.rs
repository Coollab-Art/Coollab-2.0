use compiler::data_graph::{DataGraph, ErasedDataNode};
use std::collections::HashSet;

pub fn dump_graph(root_node: &dyn ErasedDataNode, max_depth: usize, ignore_list: &[String]) -> String {
    let mut out = String::from("---\nconfig:\n  layout: elk\n---\nflowchart LR\n");
    out.push_str("    classDef collapsed fill:#EECCFF;\n");

    if let Some(data_graph) = root_node.as_any().downcast_ref::<DataGraph>() {
        let mut seen_edges = HashSet::new();
        dump_data_graph(
            &mut out,
            data_graph,
            "root",
            0,
            max_depth,
            ignore_list,
            &mut seen_edges,
            "    ",
            true, // is_top_level
        );
    } else {
        // If the root is not a DataGraph, just show it
        let name = get_variant_name(root_node);
        out.push_str(&format!("    root[\"`**{name}**`\"]\n"));
    }
    out
}

fn get_variant_name(node: &dyn ErasedDataNode) -> String {
    let debug_str = format!("{node:?}");
    debug_str
        .split_once(|c: char| c == '(' || c == '{' || c == ' ')
        .unwrap_or((&debug_str, ""))
        .0
        .trim()
        .to_string()
}

fn get_node_id(
    graph_prefix: &str,
    index: usize,
    node: &dyn ErasedDataNode,
    current_depth: usize,
    max_depth: usize,
) -> String {
    let is_subgraph =
        current_depth < max_depth && node.as_any().downcast_ref::<DataGraph>().is_some();
    if is_subgraph {
        format!("sg_{graph_prefix}_n{index}")
    } else {
        format!("{graph_prefix}_n{index}")
    }
}

fn dump_data_graph(
    out: &mut String,
    graph: &DataGraph,
    graph_prefix: &str,
    current_depth: usize,
    max_depth: usize,
    ignore_list: &[String],
    seen_edges: &mut HashSet<String>,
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
        let variant_name = get_variant_name(node);

        let is_ignored = ignore_list.iter().any(|ignored| variant_name == *ignored);

        if is_ignored {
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
        let variant_name = get_variant_name(node_ref);
        let node_id = get_node_id(graph_prefix, i, node_ref, current_depth, max_depth);

        if current_depth < max_depth {
            if let Some(subgraph) = node_ref.as_any().downcast_ref::<DataGraph>() {
                out.push_str(&format!(
                    "{indent}subgraph {node_id} [\"{variant_name}\"]\n"
                ));
                let new_indent = format!("{indent}    ");
                let new_prefix = format!("{graph_prefix}_n{i}");

                dump_data_graph(
                    out,
                    subgraph,
                    &new_prefix,
                    current_depth + 1,
                    max_depth,
                    ignore_list,
                    seen_edges,
                    &new_indent,
                    false,
                );

                out.push_str(&format!("{indent}end\n"));
                continue;
            }
        }

        // Render as a single node
        let is_collapsed_subgraph =
            current_depth == max_depth && node_ref.as_any().downcast_ref::<DataGraph>().is_some();
        let label_str = match node_ref.label() {
            Some(l) if !l.is_empty() => format!("\\n_{l}_"),
            _ => String::new(),
        };

        if is_collapsed_subgraph {
            out.push_str(&format!(
                "{indent}{node_id}[[\"`**{variant_name}**{label_str}\\n_collapsed_`\"]]:::collapsed\n"
            ));
        } else {
            out.push_str(&format!(
                "{indent}{node_id}[\"`**{variant_name}**{label_str}`\"]\n"
            ));
        }
    }

    // Render edges for this level
    for (i, node) in nodes.iter().enumerate() {
        if !visible[i] {
            continue;
        }

        let dst_id = get_node_id(graph_prefix, i, &**node, current_depth, max_depth);

        for pin in node.input_pins() {
            if let Some(address) = pin.from() {
                if !visible[address.node.0] {
                    continue;
                }

                let src_node = nodes[address.node.0].as_ref();
                let src_id = get_node_id(
                    graph_prefix,
                    address.node.0,
                    src_node,
                    current_depth,
                    max_depth,
                );

                if src_id != dst_id {
                    let edge = format!("{indent}{} -->|\"{}\"| {}\n", src_id, pin.name(), dst_id);
                    if seen_edges.insert(edge.clone()) {
                        out.push_str(&edge);
                    }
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

            let src_node = nodes[output.address.node.0].as_ref();
            let src_id = get_node_id(
                graph_prefix,
                output.address.node.0,
                src_node,
                current_depth,
                max_depth,
            );

            let edge = format!(
                "{indent}{} -->|\"{name}\"| graph_output[\"GRAPH OUTPUT\"]\n",
                src_id
            );
            if seen_edges.insert(edge.clone()) {
                out.push_str(&edge);
            }
        }
    }
}
