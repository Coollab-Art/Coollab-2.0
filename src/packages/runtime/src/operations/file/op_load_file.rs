use crate::prelude::*;
use values::prelude::Value;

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

/// The runtime op has no state beyond its desc, so it *is* the desc. Stateful
/// ops instead embed the desc as a field. See `91-IrNode Unification.md`.
///
/// Re-reads the file after a graph recompile, since the op is rebuilt with an
/// empty cache. See `148-Load Image Split.md`.
pub type OpLoadFile = OpLoadFileDesc;

impl Operation for OpLoadFileDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("LoadFile")
    }

    #[instrument(skip(ctx))]
    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let value = ctx.resolve_value(self.path.from)?;
        let Value::Path(path) = value else {
            return Err(format!("LoadFile path pin fed by non-Path value {value:?}").into());
        };
        if path.raw().as_os_str().is_empty() {
            return Ok(vec![Data::Bytes(BytesData(Arc::new(vec![])))]);
        }
        let canonical_path = path.canonical()?;
        let bytes = std::fs::read(canonical_path).map_err(|e| {
            format!(
                "Failed to read '{}': {e} - check the path exists and is readable",
                canonical_path.display()
            )
        })?;
        Ok(vec![Data::Bytes(BytesData(Arc::new(bytes)))])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}
