//! ISF-specific test input: walking `isf-tests/` for `.fs` files and turning
//! them into `RuntimeGraphDesc`s via the compiler. The runner side
//! (`test_runner`) calls these from the `TestInput::Isf` branch.

use crate::test_config_json::{load_test_cases, TestCase};
use crate::Result;
use compiler::isf;
use compiler::link::{finalize_for_runtime, resolve_input_pins_in_module_graph};
use runtime_desc::prelude::{
    DataSource, RtnLoadImageDesc, RuntimeGraphDesc, RuntimeNodeDesc, RuntimeNodeIndex,
};
use std::path::{Path, PathBuf};
use values::prelude::{PathValue, Value};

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
/// with how `RuntimeGraphTestSpec::new` loads cases eagerly at registration:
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

/// Every ISF image input pin is wired to a single shared `LoadImage`
/// node feeding the same default test image
/// (matches the official ISF preview website).
pub fn build_isf_graph(path: &Path) -> Result<RuntimeGraphDesc> {
    let isf_stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| "ISF file should have a valid UTF-8 stem".to_owned())?;
    let isf_folder = path.parent().unwrap_or(Path::new("."));

    let isf_content =
        std::fs::read_to_string(path).map_err(|e| format!("Failed to read ISF file: {e}"))?;

    let mut module = isf::compile(isf_folder, &isf_content, &format!("{isf_stem}.fs"))
        .map_err(|e| format!("Compilation failed: {e}"))?;

    // One shared LoadImage feeding every pin: avoids loading and caching the
    // texture once per pin when an ISF samples multiple inputs.
    let pin_count = module.graph.input_pins.len();
    let sources: Vec<Option<RuntimeNodeIndex>> = if pin_count == 0 {
        Vec::new()
    } else {
        let test_image_path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("test-images/isf_test_image.png");
        let shared_load = module
            .graph
            .add_node(RuntimeNodeDesc::LoadImage(RtnLoadImageDesc {
                label: Some("ISF test image)".to_owned()),
                path: DataSource::Constant(Value::Path(PathValue::new(test_image_path))),
                is_hot_reloaded: false,
            }));
        vec![Some(shared_load); pin_count]
    };
    resolve_input_pins_in_module_graph(&mut module.graph, &sources)
        .map_err(|e| format!("Failed to wire input pins: {e}"))?;

    Ok(finalize_for_runtime(module))
}
