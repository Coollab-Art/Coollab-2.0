use clap::ValueEnum;
use compiler::data_graph::DataNode;
use compiler::ir::IrGraph;

#[derive(Debug, Clone, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "lower")]
pub enum GraphDumpFormat {
    Mermaid,
}

pub fn dump_graph(graph: &IrGraph, format: &GraphDumpFormat) -> String {
    match format {
        GraphDumpFormat::Mermaid => dump_mermaid(graph),
    }
}

fn dump_mermaid(graph: &IrGraph) -> String {
    let mut out = String::from("graph TD\n");

    for (i, node) in graph.nodes.iter().enumerate() {
        let debug_str = format!("{node:?}");
        let variant_name = debug_str
            .split_once('(')
            .unwrap_or((&debug_str, ""))
            .0
            .trim();
        match node.label() {
            Some(label) if !label.is_empty() => {
                out.push_str(&format!(
                    "    node{i}[\"`**{variant_name}**\n_{label}_`\"]\n"
                ));
            }
            _ => out.push_str(&format!("    node{i}[\"`**{variant_name}**`\"]\n")),
        }
    }

    for (i, node) in graph.nodes.iter().enumerate() {
        for pin in node.input_pins() {
            if let Some(address) = pin.from() {
                out.push_str(&format!(
                    "    node{} -->|\"{}\"| node{i}\n",
                    address.node.0,
                    pin.name()
                ));
            }
        }
    }

    for output in &graph.outputs {
        out.push_str(&format!(
            "    node{} -->|\"{}\"| graph_output[\"GRAPH OUTPUT\"]\n",
            output.from.node.0, output.name
        ));
    }

    out
}
