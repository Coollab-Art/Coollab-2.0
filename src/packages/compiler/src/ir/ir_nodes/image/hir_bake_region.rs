use crate::hir_graph::{HirNode, StaticOutputs};
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, OutputPin};
use runtime::operations::prelude::*;

/// The region a bake covers, evaluated each frame on the CPU, so an animated distance regrows it
/// without a recompile: the frame of `frame_size` grown by each of `dilations` - the union of the
/// frame and of each - and its size at the density `frame_size` gives, capped at the GPU's
/// largest texture with a warning naming it by its label (`OpBakeRegion`). See `insert_bakes`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpBakeRegion)]
pub struct HirBakeRegion {
    pub label: Option<String>,
    pub frame_size: InputPin<DtyImageSize>,
    pub(crate) dilations: Vec<InputPin<DtyNumber>>,
}

impl HirBakeRegion {
    /// Dilated by nothing yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Dilated by what `dilation` gives too.
    pub fn add_dilation(&mut self, dilation: OutputPin<DtyNumber>) {
        let mut pin = InputPin::new(format!("dilation_{}", self.dilations.len()));
        pin.connect(dilation);
        self.dilations.push(pin);
    }
}

#[derive(StaticOutputs, Clone, Copy)]
pub struct BakeRegionOutputs {
    pub size: OutputPin<DtyImageSize>,
    pub region: OutputPin<DtyRegion2D>,
}

impl_ir_node!(HirBakeRegion => outputs BakeRegionOutputs, BakeRegion);
