// See `Variable System Refactor.md`
use runtime_desc::prelude::InternalVariableId;
use variables::prelude::{FloatData, IntData, VariableData};

/// Runtime-internal variables that are not exposed to the user.
/// Unlike the Blackboard, these are a fixed set known at compile time.
#[derive(Debug)]
pub struct InternalVariables {
    pub delta_time: VariableData,
    pub frame_index: VariableData,
}

impl Default for InternalVariables {
    fn default() -> Self {
        Self {
            delta_time: VariableData::Float(FloatData(0.0)),
            frame_index: VariableData::Int(IntData(0)),
        }
    }
}

impl InternalVariables {
    pub fn get(&self, var: InternalVariableId) -> &VariableData {
        match var {
            InternalVariableId::DeltaTime => &self.delta_time,
            InternalVariableId::FrameIndex => &self.frame_index,
        }
    }
}
