// TODO ensure that width and height are >= 1?
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct ImageSize {
    pub width: u32,
    pub height: u32,
}
