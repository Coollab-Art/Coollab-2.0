use crate::prelude::*;

/// One bind group's layout shape, baked as config on `OpBindGroupLayout`.
/// Name-free: the shader-side names were resolved to binding numbers at graph
/// build (`BindGroupLayouts::resolve_group_bindings`) and the runtime binds
/// positionally. See
/// `114-Positional Runtime Bind Groups.md`.
#[derive(Debug, Clone, PartialEq, Default, Hash)]
pub struct BindGroupLayoutDesc {
    pub entries: Vec<wgpu::BindGroupLayoutEntry>,
}

/// Builds one `wgpu::BindGroupLayout` from its baked descriptor. All fields are
/// build-time config, so the layout is created once, at instantiation; it flows
/// out as `Data::BindGroupLayout` into the pipeline that links against it
/// (`OpRenderPipeline`, `OpComputePipeline`), which carries it on to the passes
/// building their bind groups on it.
#[derive(Debug, Clone, Hash)]
pub struct OpBindGroupLayout {
    pub label: Option<String>,
    pub layout: BindGroupLayoutDesc,
}

impl OpBindGroupLayout {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![]
    }
}

impl Execute for OpBindGroupLayout {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("BindGroupLayout")
    }

    fn execute(&self, ctx: &mut GpuContext) -> Result<OpOutput> {
        let layout =
            ctx.shared
                .gpu
                .device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    entries: &self.layout.entries,
                    label: None,
                });
        Ok(OpOutput::Ready(vec![Data::BindGroupLayout(
            BindGroupLayoutData { layout },
        )]))
    }
}
