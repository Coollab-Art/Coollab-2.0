use crate::Result;
use crate::load_test_cases::load_test_cases;
use crate::test_definition::{Kind, TestDefinition};
use compiler_backend::ir::{IrGraph, IrnConstant, IrnLoadImage};
use compiler_frontend::link::wrap_module_as_subgraph;
use compiler_frontend::shadertoy;
use std::path::{Path, PathBuf};
use values::prelude::PathValue;

pub fn tests() -> Vec<TestDefinition> {
    walkdir::WalkDir::new(folder_root())
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "frag"))
        .map(|entry| entry.into_path())
        .map(test_spec)
        .collect()
}

fn folder_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/shadertoy_tests")
}

fn isf_relative_dir(isf_file: &Path) -> String {
    let parent = isf_file
        .parent()
        .unwrap_or_else(|| panic!("ISF file '{}' has no parent directory", isf_file.display()));
    let stripped = parent.strip_prefix(folder_root()).unwrap_or_else(|_| {
        panic!(
            "ISF file '{}' is not under folder_root '{}' - bug: callers should only \
             pass paths from collect_isf_files()",
            isf_file.display(),
            folder_root().display(),
        )
    });
    stripped
        .to_str()
        .unwrap_or_else(|| panic!("ISF path is not valid UTF-8: {}", isf_file.display()))
        .replace('\\', "/")
}

fn test_spec(path: PathBuf) -> TestDefinition {
    let file = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_else(|| {
            panic!(
                "File '{}' has no UTF-8 file stem to use as a test name",
                path.display()
            )
        })
        .to_owned();
    let folder = isf_relative_dir(&path);
    let test_cases = load_test_cases(&path.with_extension("json5")).unwrap_or_else(|e| {
        panic!(
            "Failed to load ISF test config for '{}': {e}",
            path.display()
        )
    });
    TestDefinition {
        file,
        folder,
        kind: Kind::Shadertoy,
        test_cases,
        build_irgraph: Box::new(move || build_ir_graph(&path)),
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
fn build_ir_graph(path: &Path) -> Result<IrGraph> {
    let isf_stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| "ISF file should have a valid UTF-8 stem".to_owned())?;
    let isf_folder = path.parent().unwrap_or(Path::new("."));

    let isf_content =
        std::fs::read_to_string(path).map_err(|e| format!("Failed to read ISF file: {e}"))?;

    let module =
        shadertoy::compile(&isf_content).map_err(|e| format!("Compilation failed: {e}"))?;

    Ok(module)
}
