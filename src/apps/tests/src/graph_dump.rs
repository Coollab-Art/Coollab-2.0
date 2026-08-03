use clap::ValueEnum;
use compiler_backend::ir::{Ir, IrNode, IrNodeView};

#[derive(Debug, Clone, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "lower")]
pub enum GraphDumpFormat {
    Mermaid,
}

pub fn dump_graph(ir: &Ir, format: &GraphDumpFormat) -> String {
    match format {
        GraphDumpFormat::Mermaid => dump_mermaid(ir),
    }
}

fn dump_mermaid(ir: &Ir) -> String {
    let mut out = String::new();
    if let IrNode::Graph(graph) = &ir.node {
        out.push_str("graph TD\n");

        for (i, node) in graph.nodes.iter().enumerate() {
            let debug_str = format!("{:?}", node);
            let variant_name = debug_str
                .split_once('(')
                .unwrap_or((&debug_str, ""))
                .0
                .trim();
            let label = node.label().unwrap_or("");
            if label.is_empty() {
                out.push_str(&format!("    node{i}[\"`**{variant_name}**`\"]\n"));
            } else {
                out.push_str(&format!(
                    "    node{i}[\"`**{variant_name}**\n_{label}_`\"]\n"
                ));
            }
        }

        for (i, node) in graph.nodes.iter().enumerate() {
            for pin in node.input_pins() {
                if let Some(addr) = pin.from() {
                    let from_idx = addr.node.0;
                    let pin_name = pin.name();
                    out.push_str(&format!(
                        "    node{} -->|\"{}\"| node{}\n",
                        from_idx, pin_name, i
                    ));
                }
            }
        }

        for (name, addr) in &graph.outputs {
            let from_idx = addr.node.0;
            out.push_str(&format!(
                "    node{} -->|\"{}\"| graph_output[\"GRAPH OUTPUT\"]\n",
                from_idx, name
            ));
        }
    }
    out
}
