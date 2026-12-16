use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use slots::{ClockRole, InheritedRole};

/// Per-character fall-in: each character starts `fall_distance` pixels above its
/// final position and fades in, staggered by `delay_per_char`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpAnimateTextFall)]
pub struct HirAnimateTextFall {
    pub label: Option<String>,
    pub text: InputPin<DtyRichText>,
    #[hir_node(inherited_role = InheritedRole::Clock(ClockRole::CurrentTime))]
    #[hir_node(cpu_value_encodings)]
    pub current_time: InputPin<DtyTimePoint>,
    /// How long each character's fall lasts.
    #[hir_node(cpu_value_encodings)]
    pub duration: InputPin<DtyDuration>,
    #[hir_node(cpu_value_encodings)]
    pub delay_per_char: InputPin<DtyDuration>,
    pub fall_distance: InputPin<DtyNumber>,
}

impl HirAnimateTextFall {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(boxed HirAnimateTextFall => DtyRichText, AnimateTextFall);
