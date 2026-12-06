use crate::hir_graph::{HirNode, StaticOutputs};
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, OutputPin};
use runtime::operations::prelude::*;

/// The region a bake covers, evaluated each frame on the CPU, so an animated distance regrows it
/// without a recompile: the frame of `frame_size` grown by each of `growths` - their union - and
/// its size at the density `frame_size` gives, capped at the GPU's largest texture with a warning
/// (`OpBakeRegion`). See `insert_bakes`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpBakeRegion)]
#[hir_node(no_default)]
pub struct HirBakeRegion {
    pub label: Option<String>,
    pub frame_size: InputPin<DtyImageSize>,
    pub growths: Vec<InputPin<DtyNumber>>,
    /// What the bake is of, as its warnings name it.
    pub bake: String,
    /// Each reader of the bake reading it anywhere, as its warning names it.
    pub reads_anywhere: Vec<String>,
}

impl HirBakeRegion {
    /// Of a bake its warnings name `bake`, growing by nothing yet.
    pub fn new(bake: String) -> Self {
        hir_bake_region_with_pins!({
            label: None,
            growths: Vec::new(),
            bake,
            reads_anywhere: Vec::new(),
        })
    }

    /// Grown by what `growth` gives too.
    pub fn add_growth(&mut self, growth: OutputPin<DtyNumber>) {
        let mut pin = InputPin::new(format!("growth_{}", self.growths.len()));
        pin.connect(growth);
        self.growths.push(pin);
    }
}

#[derive(StaticOutputs, Clone, Copy)]
pub struct BakeRegionOutputs {
    pub size: OutputPin<DtyImageSize>,
    pub min: OutputPin<DtyVector2>,
    pub max: OutputPin<DtyVector2>,
}

impl_ir_node!(HirBakeRegion => outputs BakeRegionOutputs, BakeRegion);
