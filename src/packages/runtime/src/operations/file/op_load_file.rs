use crate::prelude::*;
#[cfg(target_arch = "wasm32")]
use utils::desktop_only;
use values::prelude::{PathValue, Value};

#[derive(Debug, Clone)]
pub struct OpLoadFileDesc {
    pub label: Option<String>,
    pub path: InputPin<DtyPath>,
    // TODO(LoadFile) wire up file watcher and reload when this is true. That
    // watcher is also where `version()` would stop being a pure function of the
    // path pin and start folding in the file's own version.
    pub is_hot_reloaded: bool,
}

impl OpLoadFileDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.path.from]
    }
}

/// Re-reads the file after a graph recompile, since the op is rebuilt with an
/// empty cache. See `148-Load Image Split.md`.
pub type OpLoadFile = OpLoadFileDesc;

impl Operation for OpLoadFileDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("LoadFile")
    }

    #[instrument(level = "trace", skip_all)]
    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let value = ctx.resolve_value(self.path.from)?;
        let Value::Path(path) = value else {
            return Err(user_error!(
                "LoadFile path pin fed by non-Path value {value:?}"
            ));
        };
        if path.raw().as_os_str().is_empty() {
            return Ok(vec![Data::Bytes(BytesData(Arc::new(vec![])))]);
        }
        Ok(vec![Data::Bytes(BytesData(Arc::new(read_file(&path)?)))])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}

// TODO(Runtime) Runs on the UI thread, inside the render: a Blocking-lane job the runtime hands to a spawner, keeping the previous output meanwhile.
#[cfg(not(target_arch = "wasm32"))]
fn read_file(path: &PathValue) -> Result<Vec<u8>> {
    let canonical_path = path.canonical()?;
    std::fs::read(canonical_path)
        .with_context(|| format!("Failed to read '{}'", canonical_path.display()))
        .fix("check the path exists and is readable")
}

// TODO(Web) a file the user picked, or one fetched from the page's server: a
// different feature with its own node, since a browser has no path to read.
#[cfg(target_arch = "wasm32")]
fn read_file(_path: &PathValue) -> Result<Vec<u8>> {
    Err(desktop_only!("Loading a file by its path"))
}
