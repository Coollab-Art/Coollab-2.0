use crate::operations::wgpu;

/// One bind group's layout shape, baked as config on `OpBindGroupLayoutDesc`.
/// Name-free: the shader-side names were consumed at graph build (lowering
/// `IrnBindGroup`) and the runtime binds positionally. See
/// `114-Positional Runtime Bind Groups.md`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BindGroupLayoutDesc {
    pub entries: Vec<wgpu::BindGroupLayoutEntry>,
}
