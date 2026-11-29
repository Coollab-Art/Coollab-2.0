use crate::hir_graph::{HirNode, StaticOutputs};
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, OutputPin};
use runtime::operations::prelude::*;

/// A pool's capacity grown before a frame's steps, so births the CPU knows
/// of fit at once (`OpPresizePool`).
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpPresizePool)]
pub struct HirPresizePool {
    pub label: Option<String>,
    pub capacity: InputPin<DtyInteger>,
    /// The slots it needs before these births.
    pub needed: InputPin<DtyInteger>,
    /// Every birth presized for so far, modulo 2^32.
    pub births_presized: InputPin<DtyInteger>,
    pub births: InputPin<DtyCount>,
}

impl HirPresizePool {
    pub fn new() -> Self {
        Self::default()
    }
}

#[derive(StaticOutputs)]
pub struct PresizePoolOutputs {
    pub capacity: OutputPin<DtyInteger>,
    /// `needed` with the births known on the CPU added.
    pub needed: OutputPin<DtyInteger>,
    /// `births_presized` with them added, modulo 2^32.
    pub births_presized: OutputPin<DtyInteger>,
}

impl_ir_node!(boxed HirPresizePool => outputs PresizePoolOutputs, PresizePool);
