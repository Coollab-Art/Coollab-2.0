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

/// A `wgpu::BindGroupLayout` built from its baked descriptor, at instantiation.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpBindGroupLayout {
    pub layout: BindGroupLayoutDesc,
}

impl Execute for OpBindGroupLayout {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let label = Some(ctx.op_label()?);
        let gpu = ctx.shared.gpu;
        let layout = gpu.catch_errors("create a bind group layout", || {
            gpu.device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    entries: &self.layout.entries,
                    label,
                })
        })?;
        Ok(ExecuteOutcome::Ready(vec![Data::BindGroupLayout(
            BindGroupLayoutData { layout },
        )]))
    }
}

impl OpTraits for OpBindGroupLayout {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        output_types: || Some(vec![DtyBindGroupLayout::data_type()]),
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
