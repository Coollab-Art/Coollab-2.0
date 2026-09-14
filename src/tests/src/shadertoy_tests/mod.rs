use crate::Result;
use crate::test_definition::TestDef;
use crate::test_discovery::{DiscoveredTest, KindLayout, discover_tests, sources_from_entries};
use crate::test_kind::Kind;
use compiler::data_graph::{DataGraph, ErasedDataNode};
use compiler::shadertoy::DtnShadertoy;
use std::path::Path;

/// A single-file Shadertoy test is `<group>/<name>.frag`; one that also needs a
/// config becomes `<group>/<name>/shader.frag` + `config.json5`. See
/// `test_discovery`.
pub fn tests() -> Result<Vec<TestDef>> {
    discover_tests(&KindLayout {
        root: Path::new(env!("CARGO_MANIFEST_DIR")).join("src/shadertoy_tests"),
        entry_extensions: vec!["frag".to_owned()],
        entry_stem: "shader",
    })?
    .into_iter()
    .map(test_def)
    .collect()
}

fn test_def(test: DiscoveredTest) -> Result<TestDef> {
    let variants = test.load_variants()?;
    Ok(TestDef {
        name: test.name,
        group: test.group,
        kind: Kind::Shadertoy,
        sources: sources_from_entries(test.entries, build_shadertoy_node),
        variants,
    })
}

fn build_shadertoy_node(path: &Path) -> Result<Box<dyn ErasedDataNode>> {
    let shader_code =
        std::fs::read_to_string(path).map_err(|e| format!("Failed to read Shadertoy file: {e}"))?;

    let mut graph = DataGraph::new();
    let image = graph.add_node(DtnShadertoy::new(shader_code));
    graph.set_output(image);
    Ok(Box::new(graph))
}
