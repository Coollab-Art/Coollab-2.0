use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use slots::{ClockRole, InheritedRole};

/// Per-character spin-in: each character starts rotated by `rotation_distance`
/// degrees (about its own center) and eases to upright, staggered by
/// `delay_per_char` seconds.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpAnimateTextRotate)]
pub struct DtnAnimateTextRotate {
    pub label: Option<String>,
    pub text: InputPin<DtyRichText>,
    #[data_node(inherited_role = InheritedRole::Clock(ClockRole::CurrentTime))]
    #[data_node(accepts = ::slots::Accepts::held_by_value(::slots::TypeKind::TimePoint))]
    pub current_time: InputPin<DtyTimePoint>,
    /// How long each character's rotation lasts, in seconds.
    pub duration: InputPin<DtyNumber>,
    pub delay_per_char: InputPin<DtyNumber>,
    /// In degrees.
    pub rotation_distance: InputPin<DtyNumber>,
}

impl DtnAnimateTextRotate {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(boxed DtnAnimateTextRotate => DtyRichText, AnimateTextRotate);
