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
    pub label: Option<String>,
    pub layout: BindGroupLayoutDesc,
}

impl Execute for OpBindGroupLayout {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let gpu = ctx.shared.gpu;
        let layout = gpu.catch_errors("create a bind group layout", || {
            gpu.device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    entries: &self.layout.entries,
                    label: self.label.as_deref(),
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
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        key_kind: |_| KeyKind::Pure,
        config_key: |op, _| Ok(Key::of(op)),
        call_slots: |_, _| Ok(CallSlots::None),
        predicted_calls: |_, _, _| Ok(PredictedCalls::Known(Vec::new())),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
