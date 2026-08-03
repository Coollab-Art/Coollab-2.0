use crate::Result;
use crate::load_test_cases::load_test_cases;
use crate::test_definition::{TestCase, TestDef};
use crate::test_kind::Kind;
use compiler_backend::ir::{Ir, IrConstructionCtx};
use std::path::{Path, PathBuf};

pub fn tests() -> Vec<TestDef> {
    collect_model_files()
        .into_iter()
        .map(model_test_spec)
        .collect()
}

const SUPPORTED_EXTENSIONS: &[&str] = &[
    "3d", "3ds", "3mf", "ac", "ac3d", "acc", "amj", "ase", "ask", "b3d", "bvh", "csm", "cob",
    "dae", "dxf", "enff", "fbx", "gltf", "glb", "hmb", "ifc", "step", "iqm", "irr", "irrmesh",
    "lwo", "lws", "lxo", "m3d", "md2", "md3", "md5", "mdc", "mdl", "mesh", "xml", "mot", "ms3d",
    "ndo", "nff", "obj", "off", "ogex", "ply", "pmx", "prj", "q3o", "q3s", "raw", "scn", "sib",
    "smd", "stp", "stl", "ter", "uc", "usd", "vta", "x", "x3d", "xgl", "zgl", "c4d",
];

fn collect_model_files() -> Vec<PathBuf> {
    // If the models root doesn't exist yet, just return empty list
    let root = models_root();
    if !root.exists() {
        return vec![];
    }

    walkdir::WalkDir::new(root)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|entry| {
            entry.file_type().is_file()
                && entry.path().extension().is_some_and(|ext| {
                    let ext_str = ext.to_string_lossy().to_lowercase();
                    SUPPORTED_EXTENSIONS.contains(&ext_str.as_str())
                })
                // Ignore DS_Store or other common hidden files
                && !entry.file_name().to_string_lossy().starts_with('.')
        })
        .map(|entry| entry.into_path())
        .collect()
}

fn models_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/models_tests")
}

fn models_relative_dir(model_file: &Path) -> String {
    let parent = model_file.parent().unwrap_or_else(|| {
        panic!(
            "Model file '{}' has no parent directory",
            model_file.display()
        )
    });
    let stripped = parent.strip_prefix(models_root()).unwrap_or_else(|_| {
        panic!(
            "Model file '{}' is not under models_root '{}' - bug: callers should only \
             pass paths from collect_model_files()",
            model_file.display(),
            models_root().display(),
        )
    });
    stripped
        .to_str()
        .unwrap_or_else(|| panic!("Model path is not valid UTF-8: {}", model_file.display()))
        .replace('\\', "_")
        .replace('/', "_")
}

fn load_model_test_cases(path: &Path) -> Result<Vec<TestCase>> {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| "Model file should have a valid UTF-8 stem".to_owned())?;
    let folder = path.parent().unwrap_or(Path::new("."));
    let config_path = folder.join(format!("{stem}.json5"));
    if !config_path.exists() {
        return Ok(vec![TestCase::default()]);
    }
    load_test_cases(&config_path).map_err(|e| format!("Failed to load test config: {e}").into())
}

fn model_test_spec(path: PathBuf) -> TestDef {
    let file = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_else(|| {
            panic!(
                "Model file '{}' has no UTF-8 file stem to use as a test name",
                path.display()
            )
        })
        .to_owned();
    let folder = models_relative_dir(&path);
    let test_cases = load_model_test_cases(&path).unwrap_or_else(|e| {
        panic!(
            "Failed to load model test config for '{}': {e}",
            path.display()
        )
    });
    TestDef {
        file,
        folder,
        kind: Kind::Models,
        test_cases,
        build_irgraph: Box::new(move || build_model_graph(&path)),
    }
}

fn build_model_graph(path: &Path) -> Result<Ir> {
    let mut ctx = IrConstructionCtx::default();
    match compiler_frontend::renderer_3d::compile_scene(path, &mut ctx) {
        Ok(ir) => Ok(ir),
        Err(e) => Err(format!("Compile error: {}", e).into()),
    }
}
