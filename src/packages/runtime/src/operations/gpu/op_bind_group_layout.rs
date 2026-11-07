use crate::prelude::*;

/// One bind group's layout shape, baked as config on `OpBindGroupLayoutDesc`.
/// Name-free: the shader-side names were consumed at graph build (codegen
/// `DtnBindGroup`) and the runtime binds positionally. See
/// `114-Positional Runtime Bind Groups.md`.
#[derive(Debug, Clone, PartialEq, Default, Hash)]
pub struct BindGroupLayoutDesc {
    pub entries: Vec<wgpu::BindGroupLayoutEntry>,
}

/// Builds one `wgpu::BindGroupLayout` from its baked descriptor. All fields are
/// build-time config, so the layout is created exactly once per sequence; it
/// flows out as `Data::BindGroupLayout`, shared *by identity* between the
/// pipeline that links against it (`OpRenderPipeline`) and the bind groups
/// built from it (`OpBindGroup`).
#[derive(Debug, Clone, Hash)]
pub struct OpBindGroupLayoutDesc {
    pub label: Option<String>,
    pub layout: BindGroupLayoutDesc,
}

impl OpBindGroupLayoutDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![]
    }
}

pub type OpBindGroupLayout = OpBindGroupLayoutDesc;

impl Operation for OpBindGroupLayout {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("BindGroupLayout")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let layout = ctx
            .gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                entries: &self.layout.entries,
                label: None,
            });
        Ok(vec![Data::BindGroupLayout(BindGroupLayoutData { layout })])
    }

    fn kind(&self) -> OpKind {
        OpKind::Gpu
    }

    fn version(&self, _ctx: &ResolveContext) -> Result<OpVersion> {
        Ok(OpVersion::NeverChanges)
    }
}
