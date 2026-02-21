use crate::prelude::*;

pub trait RuntimeNode: Send + Sync + std::fmt::Debug {
    fn execute(&self, ctx: &RuntimeContextHandle, render_size: ImageSize) -> RuntimeData;
}
