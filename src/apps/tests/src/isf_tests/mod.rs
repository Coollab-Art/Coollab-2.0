//! ISF test kind: walks `src/isf_tests/` for `.fs` shader files and turns each
//! into a `TestSpec` (the converged form the runner executes). `tests()` is the
//! kind's whole public surface, called from `discovery`'s kinds registry.

use crate::Result;
use crate::test_config_json::{TestCase, load_test_cases};
use crate::test_spec::{Kind, TestSpec};
use compiler_backend::ir::{IrGraph, IrnConstant, IrnLoadImage};
use compiler_frontend::isf;
use compiler_frontend::link::wrap_module_as_subgraph;
use std::path::{Path, PathBuf};
use values::prelude::PathValue;

/// Every ISF `.fs` file under the ISF root, converged to `TestSpec`s.
pub fn tests() -> Vec<TestSpec> {
    collect_isf_files().into_iter().map(isf_test_spec).collect()
}

fn isf_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/isf_tests")
}

/// Walk the ISF root recursively for `.fs` source files.
fn collect_isf_files() -> Vec<PathBuf> {
    walkdir::WalkDir::new(isf_root())
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "fs"))
        .map(|entry| entry.into_path())
        .collect()
}

/// Path of `isf_file` relative to `isf_root()`, with `/` separators.
/// Panics if `isf_file` isn't a descendant of the ISF root or its path
/// can't be expressed as UTF-8: callers are expected to pass only paths
/// from `collect_isf_files`.
fn isf_relative_dir(isf_file: &Path) -> String {
    let parent = isf_file
        .parent()
        .unwrap_or_else(|| panic!("ISF file '{}' has no parent directory", isf_file.display()));
    let stripped = parent.strip_prefix(isf_root()).unwrap_or_else(|_| {
        panic!(
            "ISF file '{}' is not under isf_root '{}' - bug: callers should only \
             pass paths from collect_isf_files()",
            isf_file.display(),
            isf_root().display(),
        )
    });
    stripped
        .to_str()
        .unwrap_or_else(|| panic!("ISF path is not valid UTF-8: {}", isf_file.display()))
        .replace('\\', "/")
}

/// Load the sidecar JSON5 (`<stem>.json5`) next to `path` and return its
/// test cases (or a single default case when no sidecar exists). Cases load
/// eagerly at discovery so any malformed sidecar surfaces then, not mid-run.
fn load_isf_test_cases(path: &Path) -> Result<Vec<TestCase>> {
    let isf_stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| "ISF file should have a valid UTF-8 stem".to_owned())?;
    let isf_folder = path.parent().unwrap_or(Path::new("."));
    let config_path = isf_folder.join(format!("{isf_stem}.json5"));
    load_test_cases(&config_path).map_err(|e| format!("Failed to load test config: {e}"))
}

/// Build the converged `TestSpec` for one ISF `.fs` file. Loads its cases
/// eagerly so a malformed sidecar surfaces at discovery, not mid-run; the
/// `build` closure captures the path and compiles it on demand.
fn isf_test_spec(path: PathBuf) -> TestSpec {
    let file = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_else(|| {
            panic!(
                "ISF file '{}' has no UTF-8 file stem to use as a test name",
                path.display()
            )
        })
        .to_owned();
    let folder = isf_relative_dir(&path);
    let test_cases = load_isf_test_cases(&path).unwrap_or_else(|e| {
        panic!(
            "Failed to load ISF test config for '{}': {e}",
            path.display()
        )
    });
    TestSpec {
        file,
        folder,
        kind: Kind::Isf,
        test_cases,
        build: Box::new(move || build_isf_graph(&path)),
    }
}

/// Every ISF image input pin is wired to a single shared `IrnLoadImage`
/// node feeding the same default test image
/// (matches the official ISF preview website).
///
/// A module with no image inputs is returned as-is (a flat top-level graph). One
/// with image inputs is wrapped as a `IrnSubgraph` whose pins are plugged by a
/// shared test-image `IrnLoadImage`; the caller-plugs model leaves any extra pins
/// unwired (they lower to magenta). The runtime `lower`s the returned `IrGraph`.
fn build_isf_graph(path: &Path) -> Result<IrGraph> {
    let isf_stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| "ISF file should have a valid UTF-8 stem".to_owned())?;
    let isf_folder = path.parent().unwrap_or(Path::new("."));

    let isf_content =
        std::fs::read_to_string(path).map_err(|e| format!("Failed to read ISF file: {e}"))?;

    let module = isf::compile(isf_folder, &isf_content, &format!("{isf_stem}.fs"))
        .map_err(|e| format!("Compilation failed: {e}"))?;

    let pin_count = module.graph.signature_input_pins.len();
    let graph = if pin_count == 0 {
        module.graph
    } else {
        let mut parent = IrGraph::default();
        let subgraph = wrap_module_as_subgraph(&mut parent, module);

        // One shared LoadImage feeding every pin: avoids loading and caching the
        // texture once per pin when an ISF samples multiple inputs.
        let test_image_path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("src/isf_tests/isf_test_image.png");
        let path_source = parent.add_node(IrnConstant::new(PathValue::new(test_image_path)));
        let mut load = IrnLoadImage::new(false);
        load.label = Some("ISF test image)".to_owned());
        load.path.connect_raw(path_source);
        let shared_load = parent.add_node(load);
        for pin in 0..pin_count {
            parent.wire(subgraph, pin, shared_load);
        }
        parent.set_output(subgraph);
        parent
    };

    Ok(graph)
}
