use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use slots::{ClockRole, InheritedRole};

/// Per-character fall-in: each character starts `fall_distance` pixels above its
/// final position and fades in, staggered by `delay_per_char` seconds.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpAnimateTextFall)]
pub struct DtnAnimateTextFall {
    pub label: Option<String>,
    pub text: InputPin<DtyRichText>,
    #[data_node(inherited_role = InheritedRole::Clock(ClockRole::CurrentTime))]
    #[data_node(accepts = ::slots::Accepts::held_by_value(::slots::TypeKind::TimePoint))]
    pub current_time: InputPin<DtyTimePoint>,
    /// How long each character's fall lasts, in seconds.
    pub duration: InputPin<DtyNumber>,
    pub delay_per_char: InputPin<DtyNumber>,
    pub fall_distance: InputPin<DtyNumber>,
}

impl DtnAnimateTextFall {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(boxed DtnAnimateTextFall => DtyRichText, AnimateTextFall);
