use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use slots::{ClockRole, InheritedRole};

/// Per-character spin-in: each character starts rotated by `rotation_distance`
/// degrees (about its own center) and eases to upright, staggered by
/// `delay_per_char`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpAnimateTextRotate)]
pub struct HirAnimateTextRotate {
    pub label: Option<String>,
    pub text: InputPin<DtyRichText>,
    #[hir_node(inherited_role = InheritedRole::Clock(ClockRole::CurrentTime))]
    #[hir_node(cpu_value_encodings)]
    pub current_time: InputPin<DtyTimePoint>,
    /// How long each character's rotation lasts.
    #[hir_node(cpu_value_encodings)]
    pub duration: InputPin<DtyDuration>,
    #[hir_node(cpu_value_encodings)]
    pub delay_per_char: InputPin<DtyDuration>,
    /// In degrees.
    pub rotation_distance: InputPin<DtyNumber>,
}

impl HirAnimateTextRotate {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(boxed HirAnimateTextRotate => DtyRichText, AnimateTextRotate);
