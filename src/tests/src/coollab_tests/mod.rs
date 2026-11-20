//! Coollab's own scene formats - the node graph (`graph/`), the built-in
//! scenes (`built_in/`), the table (`table/`) - each exercised as a project
//! holds it and as the editor shows it. A test builds a [`Project`]: a graph
//! scene as a `UiGraph`, the form `coollab-formats` lowers and the editor
//! flattens its document into; the scenes its UiNodes run, each from the
//! source a project copies (an ISF or a CSV beside the test, read through its
//! format, a built-in scene by its id, an authored table, another graph); and
//! what the editor writes into the simulation from its document - the values
//! set on pins, the cells of authored tables. The kind builds it as the
//! editor's preview does (`build_preview_graph`), so a test runs the path a
//! user's project runs from the `UiGraph` on.
//!
//! The graph format has no file a test could hold instead: a graph lives in
//! its project's document, and the `.coollab-scene` file it is exported to is
//! the editor's, read back into a document (`268-Coollab-Format Snapshot Tests.md`).
//!
//! A test is written like a graph test (`graph_tests!`, through
//! `coollab_tests!`), its builder returning a [`Project`].

mod built_in;
mod graph;
mod table;

use crate::Result;
use crate::graph_tests::verify_all_files_registered;
use crate::test_definition::{Authored, IntoRoot, Root, TestDef};
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex, build_preview_graph};
use scene_format::CallableScenes;
use utils::ResultExt;

pub fn tests() -> Result<Vec<TestDef>> {
    let mut all = Vec::new();
    all.extend(built_in::tests());
    all.extend(graph::tests());
    all.extend(table::tests());
    verify_all_files_registered(&all, "coollab_tests")?;
    Ok(all)
}

/// Declares the Coollab-format tests of a group, as `graph_tests!` does a
/// group of graph tests: each builder returns a [`Project`].
#[macro_export]
macro_rules! coollab_tests {
    ($($tokens:tt)*) => {
        $crate::graph_tests!($($tokens)*);
    };
}

/// A project as the editor holds it, and what its preview shows.
pub struct Project {
    /// The graph scene shown.
    pub graph: UiGraph,
    /// Its UiNode the preview shows: an Output, as the editor shows by
    /// default, or any other, as `preview.show_node` does - the only way to
    /// see a Table, which no Output gives yet.
    pub shown: UiNodeIndex,
    /// The project's scenes, which the UiNodes run.
    pub scenes: CallableScenes,
    /// What the editor writes into the simulation from the document.
    pub authored: Authored,
}

/// The graph built as the preview builds it. A warning of the build fails the
/// test: a test shows what a scene gives, not what it degraded to.
impl IntoRoot for Project {
    fn into_root(self) -> Result<Root> {
        let (graph, warnings) = build_preview_graph(&self.graph, self.shown, &self.scenes)
            .context("building the shown graph as the preview does")?;
        if let Some(warning) = warnings.into_iter().next() {
            return Err(warning.context("building the shown graph warned"));
        }
        Ok(Root {
            node: Box::new(graph),
            authored: self.authored,
        })
    }
}
