use compiler::data_graph::{DataNode, ErasedDataNode};
use compiler::ir::{IrGraph, IrGraphDebugger, IrNode};
use compiler::pin::InputPinGroup;
use std::collections::HashSet;

fn get_variant_name_ir(node: &IrNode) -> String {
    let debug_str = format!("{node:?}");
    debug_str
        .split_once(|c: char| ['(', '{', ' '].contains(&c))
        .unwrap_or((&debug_str, ""))
        .0
        .trim()
        .to_string()
}

#[derive(Debug, Clone)]
pub struct DebugGroup {
    pub name: String,
    pub label: Option<String>,
    pub start_index: usize,
    pub end_index: usize,
    pub children: Vec<DebugGroup>,
}

#[derive(Default)]
pub struct GraphTracker {
    pub debug_groups: Vec<DebugGroup>,
    pub debug_group_stack: Vec<DebugGroup>,
}

impl IrGraphDebugger for GraphTracker {
    fn push_group(&mut self, name: String, label: Option<String>, start_index: usize) {
        self.debug_group_stack.push(DebugGroup {
            name,
            label,
            start_index,
            end_index: 0,
            children: Vec::new(),
        });
    }

    fn pop_group(&mut self, end_index: usize) {
        if let Some(mut group) = self.debug_group_stack.pop() {
            group.end_index = end_index;
            if let Some(parent) = self.debug_group_stack.last_mut() {
                parent.children.push(group);
            } else {
                self.debug_groups.push(group);
            }
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

// TODO(Tests) A placed scene dumps as one call: its function is compiled on its
// own (`224-Scenes as Called Functions.md`), so an ISF test's passes are not in
// the graph dumped here. Dump the callees' graphs too.
pub fn dump_graph(
    root_node: &dyn ErasedDataNode,
    max_depth: usize,
    ignore_list: &[String],
) -> String {
    let max_depth = if max_depth == 0 {
        usize::MAX
    } else {
        max_depth
    };
    let mut out = String::from("---\nconfig:\n  layout: elk\n---\nflowchart LR\n");
    out.push_str("    classDef collapsed fill:#EECCFF;\n");

    let mut ir_graph = IrGraph::new();
    let tracker = std::sync::Arc::new(std::sync::Mutex::new(GraphTracker::default()));
    ir_graph.debugger = Some(tracker.clone());

    let _ = root_node.clone_box().expand_into_dyn(&mut ir_graph);

    let mut seen_edges = HashSet::new();

    struct FlatGroup {
        name: String,
        label: Option<String>,
        children: Vec<usize>,
        ir_nodes: Vec<usize>,
    }

    let mut flat_groups: Vec<FlatGroup> = Vec::new();
    let mut node_to_group: Vec<Vec<usize>> = vec![Vec::new(); ir_graph.nodes.len()];

    fn process_groups(
        debug_groups: &[DebugGroup],
        flat_groups: &mut Vec<FlatGroup>,
        node_to_group: &mut Vec<Vec<usize>>,
        current_path: &mut Vec<usize>,
    ) -> Vec<usize> {
        let mut siblings = Vec::new();
        for g in debug_groups {
            let id = flat_groups.len();
            siblings.push(id);
            flat_groups.push(FlatGroup {
                name: g.name.clone(),
                label: g.label.clone(),
                children: Vec::new(),
                ir_nodes: Vec::new(),
            });

            current_path.push(id);
            #[expect(
                clippy::needless_range_loop,
                reason = "the range is the group's span of node indices, which reads clearer than a sub-slice"
            )]
            for i in g.start_index..g.end_index {
                node_to_group[i] = current_path.clone();
            }

            let children = process_groups(&g.children, flat_groups, node_to_group, current_path);
            flat_groups[id].children = children;

            current_path.pop();
        }
        siblings
    }

    let root_groups = process_groups(
        &utils::lock(&tracker).debug_groups,
        &mut flat_groups,
        &mut node_to_group,
        &mut Vec::new(),
    );

    let mut ir_visible = vec![false; ir_graph.nodes.len()];
    let mut ir_queue = Vec::new();
    let mut is_used_as_input = vec![false; ir_graph.nodes.len()];

    for node in &ir_graph.nodes {
        for pin in node.input_pins() {
            if let Some(address) = pin.from() {
                is_used_as_input[address.node.0] = true;
            }
        }
    }

    #[expect(
        clippy::needless_range_loop,
        reason = "`i` is the node index pushed into the queue, not just a position in `is_used_as_input`"
    )]
    for i in 0..ir_graph.nodes.len() {
        if !is_used_as_input[i] {
            ir_queue.push(i);
        }
    }
    for output in &ir_graph.outputs {
        ir_queue.push(output.from.node.0);
    }

    while let Some(ir_idx) = ir_queue.pop() {
        if ir_visible[ir_idx] {
            continue;
        }

        let ir_node = &ir_graph.nodes[ir_idx];
        let variant_name = get_variant_name_ir(ir_node);

        let mut is_ignored = ignore_list.contains(&variant_name);

        for &gid in &node_to_group[ir_idx] {
            let group = &flat_groups[gid];
            if ignore_list.contains(&group.name) {
                is_ignored = true;
                break;
            }
        }

        if is_ignored {
            continue;
        }

        ir_visible[ir_idx] = true;

        for pin in ir_node.input_pins() {
            if let Some(address) = pin.from() {
                ir_queue.push(address.node.0);
            }
        }
    }

    let mut root_ir_nodes = Vec::new();
    for i in 0..ir_graph.nodes.len() {
        if !ir_visible[i] {
            continue;
        }

        let path = &node_to_group[i];
        if let Some(&last) = path.last() {
            flat_groups[last].ir_nodes.push(i);
        } else {
            root_ir_nodes.push(i);
        }
    }

    fn has_visible_nodes(gid: usize, flat_groups: &[FlatGroup]) -> bool {
        let g = &flat_groups[gid];
        if !g.ir_nodes.is_empty() {
            return true;
        }
        g.children
            .iter()
            .any(|&c| has_visible_nodes(c, flat_groups))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "a recursive walk threading its traversal state; a struct would only exist to pass it down"
    )]
    fn render_tree(
        out: &mut String,
        group_ids: &[usize],
        ir_nodes: &[usize],
        flat_groups: &[FlatGroup],
        ir_graph: &IrGraph,
        current_depth: usize,
        max_depth: usize,
        prefix: &str,
    ) {
        for &gid in group_ids {
            if !has_visible_nodes(gid, flat_groups) {
                continue;
            }
            let group = &flat_groups[gid];

            if current_depth >= max_depth {
                out.push_str(&format!(
                    "    {prefix}_g{gid}[\"`**{}**`\"]:::collapsed\n",
                    group.name
                ));
            } else {
                let label_str = match &group.label {
                    Some(l) => format!("<br/>_{l}_"),
                    None => String::new(),
                };
                out.push_str(&format!(
                    "    subgraph {prefix}_g{gid} [\"`**{}**{}`\"]\n",
                    group.name, label_str
                ));

                render_tree(
                    out,
                    &group.children,
                    &group.ir_nodes,
                    flat_groups,
                    ir_graph,
                    current_depth + 1,
                    max_depth,
                    prefix,
                );

                out.push_str("    end\n");
                out.push_str(&format!("    style {prefix}_g{gid} stroke:#CCAAEE\n"));
            }
        }

        if current_depth <= max_depth {
            for &i in ir_nodes {
                let ir_node = &ir_graph.nodes[i];
                let variant = get_variant_name_ir(ir_node);
                let label = match ir_node.label().filter(|l| !l.is_empty()) {
                    Some(l) => format!("<br/>_{l}_"),
                    None => String::new(),
                };
                out.push_str(&format!(
                    "        {prefix}_n{i}[\"`**{variant}**{label}`\"]\n"
                ));
            }
        }
    }

    render_tree(
        &mut out,
        &root_groups,
        &root_ir_nodes,
        &flat_groups,
        &ir_graph,
        1,
        max_depth,
        "root",
    );

    #[derive(Clone, Copy, PartialEq, Eq, Hash)]
    enum Target {
        IrNode(usize),
        Group(usize),
    }

    let get_target = |ir_idx: usize| -> Target {
        let path = &node_to_group[ir_idx];
        if path.len() >= max_depth {
            Target::Group(path[max_depth - 1])
        } else {
            Target::IrNode(ir_idx)
        }
    };

    let get_target_id = |target: Target, prefix: &str| -> String {
        match target {
            Target::IrNode(i) => format!("{prefix}_n{i}"),
            Target::Group(g) => format!("{prefix}_g{g}"),
        }
    };

    for dst_idx in 0..ir_graph.nodes.len() {
        if !ir_visible[dst_idx] {
            continue;
        }

        let dst_target = get_target(dst_idx);
        let dst_id = get_target_id(dst_target, "root");

        let ir_node = &ir_graph.nodes[dst_idx];
        for pin in ir_node.input_pins() {
            if let Some(address) = pin.from() {
                let src_idx = address.node.0;
                if !ir_visible[src_idx] {
                    continue;
                }

                let src_target = get_target(src_idx);
                let src_id = get_target_id(src_target, "root");

                if src_id != dst_id {
                    let edge = format!("    {} -->|\"{}\"| {}\n", src_id, pin.name(), dst_id);
                    if seen_edges.insert(edge.clone()) {
                        out.push_str(&edge);
                    }
                }
            }
        }
    }

    for output in &ir_graph.outputs {
        let src_idx = output.from.node.0;
        if !ir_visible[src_idx] {
            continue;
        }

        let src_target = get_target(src_idx);
        let src_id = get_target_id(src_target, "root");

        let edge = format!(
            "    {} -->|\"{}\"| graph_output[\"GRAPH OUTPUT\"]\n",
            src_id, output.name
        );
        if seen_edges.insert(edge.clone()) {
            out.push_str(&edge);
        }
    }

    out
}
