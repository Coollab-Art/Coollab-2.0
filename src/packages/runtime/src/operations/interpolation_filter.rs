use crate::operations::wgpu;
use runtime_derive::EnumDataType;
use values::EnumValueBridge;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, EnumValueBridge, EnumDataType)]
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
