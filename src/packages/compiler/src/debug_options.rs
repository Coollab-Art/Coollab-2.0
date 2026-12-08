//! The compiler's own debug options.

use crate::BakeSetting;

/// The values of [`BAKES_FORCE`].
#[derive(Clone, Copy, PartialEq, Eq, Debug, strum::VariantNames, strum::EnumIter)]
#[strum(serialize_all = "snake_case")]
pub enum BakesForce {
    AsSet,
    Auto,
    Always,
    Never,
}

utils::debug_options! {
    /// Read every function that may be read baked as this says, whatever its
    /// UiNode's bake switch: `as_set`, each as its switch says; `auto`, as
    /// the cost estimate decides; `always` or `never`. A reader that can only
    /// read an image bakes whatever this says.
    pub BAKES_FORCE: Choice<BakesForce> = "bakes.force";
}

/// The debug options a compile reads, taken once when it starts and read only from there: the
/// compile of a unit reads its graph's (`IrGraph::debug_options`), a callee's those it was made
/// under. A callee is found again, and joins a compile in flight, only under the same ones
/// (`WeakCallees`), so switching one recompiles the scenes placed too; and whoever keeps what it
/// compiled keys it by them too.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct CompileDebugOptions {
    /// What `bakes.force` sets every bake switch to; `None` while each keeps its own.
    pub forced_bakes: Option<BakeSetting>,
}

impl CompileDebugOptions {
    /// As the debug options are set now.
    pub fn current() -> Self {
        Self {
            // `None` only for a choice that is no `BakesForce`, which the declaration rules out.
            forced_bakes: match BAKES_FORCE.choice_as::<BakesForce>() {
                Some(BakesForce::Auto) => Some(BakeSetting::Auto),
                Some(BakesForce::Always) => Some(BakeSetting::Always),
                Some(BakesForce::Never) => Some(BakeSetting::Never),
                Some(BakesForce::AsSet) | None => None,
            },
        }
    }
}
