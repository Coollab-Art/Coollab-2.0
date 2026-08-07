use runtime::operations::wgpu;

/// One bind group's shader interface with each binding's shader-side name - the
/// key codegen resolves an `DtnBindGroup`'s entry pins against. Codegen strips
/// the names into the runtime's `BindGroupLayoutDesc`; the runtime binds
/// positionally. See `110-Bind Groups from Shader Reflection.md` and
/// `114-Positional Runtime Bind Groups.md`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BindGroupLayout {
    pub entries: Vec<BindGroupLayoutEntry>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BindGroupLayoutEntry {
    pub name: String,
    pub entry: wgpu::BindGroupLayoutEntry,
}
