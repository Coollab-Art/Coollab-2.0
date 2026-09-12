//! What an effect does with pictures, read off the image inputs it declares.

use crate::data_graph::DataNode;
use runtime::operations::prelude::DataType;
use utils::Result;

/// How an effect consumes images - read from the pins, so an effect filed in the
/// wrong folder is still classified correctly.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EffectRole {
    /// No image input: makes a picture from nothing.
    Generator,
    /// One image input (`inputImage`): changes a picture.
    Modifier,
    /// Two image inputs (`startImage` + `endImage`): blends between pictures,
    /// driven by a `progress`.
    Transition,
}

/// The name of a transition's progress input, fixed by the ISF convention.
pub const PROGRESS_PIN: &str = "progress";

/// The ISF convention: `inputImage` means "modify one picture", `startImage` +
/// `endImage` mean "blend between two", neither means "make one from nothing".
/// Spelled once here rather than per consumer - `161-ISF Transition Tests.md`
/// rejected letting it live in two places, and `169-Effect Previews.md` is why
/// it lives here rather than in the disabled linker.
pub fn effect_role(node: &dyn DataNode) -> Result<EffectRole> {
    let declares = |name: &str| {
        node.input_pins()
            .iter()
            .any(|pin| pin.name() == name && pin.data_type() == DataType::Image)
    };
    let label = node.label().unwrap_or("<unnamed>");

    match (declares("inputImage"), declares("startImage"), declares("endImage")) {
        (false, false, false) => Ok(EffectRole::Generator),
        (true, false, false) => Ok(EffectRole::Modifier),
        (false, true, true) => Ok(EffectRole::Transition),
        (false, true, false) => Err(format!(
            "'{label}' declares `startImage` without a matching `endImage` (the Transition convention requires both)"
        )
        .into()),
        (false, false, true) => Err(format!(
            "'{label}' declares `endImage` without a matching `startImage` (the Transition convention requires both)"
        )
        .into()),
        _ => Err(format!(
            "'{label}' declares both `inputImage` and `startImage`/`endImage`; these conventions are mutually exclusive (Modifier vs Transition)"
        )
        .into()),
    }
}
