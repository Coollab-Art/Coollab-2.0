//! ISF-specific test input: walking `isf-tests/` for `.fs` files and turning
//! them into `OpSequenceDesc`s via the compiler. The runner side
//! (`test_runner`) calls these from the `TestInput::Isf` branch.

use crate::Result;
use crate::test_config_json::{TestCase, load_test_cases};
use compiler_backend::ir::{IrGraph, IrnConstant, IrnLoadImage};
use compiler_frontend::isf;
use compiler_frontend::link::wrap_module_as_subgraph;
use std::path::{Path, PathBuf};
use values::prelude::PathValue;

pub fn isf_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("isf-tests")
}

/// Walk the ISF root recursively for `.fs` source files.
pub fn collect_isf_files() -> Vec<PathBuf> {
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
pub fn isf_relative_dir(isf_file: &Path) -> String {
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
/// test cases (or a single default case when no sidecar exists). Symmetric
/// with how `IrGraphTestSpec::new` loads cases eagerly at registration:
/// any malformed sidecar surfaces at discovery, not mid-run.
pub fn load_isf_test_cases(path: &Path) -> Result<Vec<TestCase>> {
    let isf_stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| "ISF file should have a valid UTF-8 stem".to_owned())?;
    let isf_folder = path.parent().unwrap_or(Path::new("."));
    let config_path = isf_folder.join(format!("{isf_stem}.json5"));
    load_test_cases(&config_path).map_err(|e| format!("Failed to load test config: {e}"))
}

/// Every ISF image input pin is wired to a single shared `IrnLoadImage`
/// node feeding the same default test image
/// (matches the official ISF preview website).
///
/// A module with no image inputs is returned as-is (a flat top-level graph). One
/// with image inputs is wrapped as a `IrnSubgraph` whose pins are plugged by a
/// shared test-image `IrnLoadImage`; the caller-plugs model leaves any extra pins
/// unwired (they lower to magenta). The runtime `lower`s the returned `IrGraph`.
pub fn build_isf_graph(path: &Path) -> Result<IrGraph> {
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
            Path::new(env!("CARGO_MANIFEST_DIR")).join("test-images/isf_test_image.png");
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
