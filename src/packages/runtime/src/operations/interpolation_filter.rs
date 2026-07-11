use crate::operations::wgpu;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, values::EnumValueBridge)]
pub enum InterpolationFilter {
    Linear,
    Nearest,
}

impl InterpolationFilter {
    pub fn to_wgpu(self) -> wgpu::FilterMode {
        match self {
            InterpolationFilter::Nearest => wgpu::FilterMode::Nearest,
            InterpolationFilter::Linear => wgpu::FilterMode::Linear,
        }
    }
}
