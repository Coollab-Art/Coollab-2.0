//! Whether an effect moves, asked of the compiled desc rather than of the
//! shader source - so it answers for a hand-built node graph as readily as for
//! an imported `.fs`.

use compiler::EffectRole;
use runtime::operations::prelude::{OperationDesc, RtFunctionDesc};
use values::prelude::ValueWithMetadata;

/// Whether this effect wants an animation rather than a single picture.
///
/// Ask *before* wiring a transition's `progress` to a clock: that wiring adds a
/// Time variable of its own, after which every transition reads as
/// time-dependent. See `169-Effect Previews.md`.
pub fn animates(desc: &RtFunctionDesc, role: EffectRole) -> bool {
    role == EffectRole::Transition || reads_the_clock(desc) || looks_back_a_frame(desc)
}

/// The ISF frontend declares a Time or FrameIndex variable only for a shader
/// that referenced one, so the declaration is the signal. `DATE` is not one - a
/// wall-clock date does not move within a preview (and being ambient, it never
/// reaches here anyway).
fn reads_the_clock(desc: &RtFunctionDesc) -> bool {
    desc.all_variables().iter().any(|(_, variable)| {
        matches!(
            variable.value,
            ValueWithMetadata::Time(..) | ValueWithMetadata::FrameIndex(..)
        )
    })
}

/// Feedback, simulations, trails - anything whose next frame is a function of
/// its last. Read off the frame-history ops, which `102-Frame History Feedback.md`
/// made the generic form of all feedback, so this holds for any source format.
fn looks_back_a_frame(desc: &RtFunctionDesc) -> bool {
    desc.operations.iter().any(|operation| {
        matches!(
            operation,
            OperationDesc::FrameHistoryRead(_) | OperationDesc::FrameHistoryWrite(_)
        ) || operation
            .nested_functions()
            .iter()
            .any(|nested| looks_back_a_frame(nested))
    })
}
