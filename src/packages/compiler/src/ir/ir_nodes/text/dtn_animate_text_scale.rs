use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use slots::{ClockRole, InheritedRole};

/// Per-character scale-in: each character's scale eases from `start_scale` to
/// `end_scale` (about its own center, multiplicative so chained scale
/// animations compose), staggered by `delay_per_char` seconds.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpAnimateTextScale)]
pub struct DtnAnimateTextScale {
    pub label: Option<String>,
    pub text: InputPin<DtyRichText>,
    #[data_node(inherited_role = InheritedRole::Clock(ClockRole::CurrentTime))]
    #[data_node(accepts = ::slots::Accepts::held_by_value(::slots::TypeKind::TimePoint))]
    pub current_time: InputPin<DtyTimePoint>,
    /// How long each character's scaling lasts, in seconds.
    pub duration: InputPin<DtyNumber>,
    pub delay_per_char: InputPin<DtyNumber>,
    pub start_scale: InputPin<DtyNumber>,
    pub end_scale: InputPin<DtyNumber>,
}

impl DtnAnimateTextScale {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(boxed DtnAnimateTextScale => DtyRichText, AnimateTextScale);
