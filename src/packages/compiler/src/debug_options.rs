//! The compiler's own debug options.

use crate::BakeSetting;

utils::debug_options! {
    /// Read every function that may be read baked as this says, whatever its
    /// UiNode's bake switch: `as_set`, each as its switch says; `auto`, as
    /// the cost estimate decides; `always` or `never`. A reader that can only
    /// read an image bakes whatever this says.
    pub BAKES_FORCE: Choice("as_set", "auto", "always", "never") = "bakes.force";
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
            forced_bakes: match BAKES_FORCE.choice() {
                Some("auto") => Some(BakeSetting::Auto),
                Some("always") => Some(BakeSetting::Always),
                Some("never") => Some(BakeSetting::Never),
                Some(_) | None => None,
            },
        }
    }
}
