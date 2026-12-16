use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use slots::{ClockRole, InheritedRole};

/// Per-character scale-in: each character's scale eases from `start_scale` to
/// `end_scale` (about its own center, multiplicative so chained scale
/// animations compose), staggered by `delay_per_char`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpAnimateTextScale)]
pub struct HirAnimateTextScale {
    pub label: Option<String>,
    pub text: InputPin<DtyRichText>,
    #[hir_node(inherited_role = InheritedRole::Clock(ClockRole::CurrentTime))]
    #[hir_node(cpu_value_encodings)]
    pub current_time: InputPin<DtyTimePoint>,
    /// How long each character's scaling lasts.
    #[hir_node(cpu_value_encodings)]
    pub duration: InputPin<DtyDuration>,
    #[hir_node(cpu_value_encodings)]
    pub delay_per_char: InputPin<DtyDuration>,
    pub start_scale: InputPin<DtyNumber>,
    pub end_scale: InputPin<DtyNumber>,
}

impl HirAnimateTextScale {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(boxed HirAnimateTextScale => DtyRichText, AnimateTextScale);
