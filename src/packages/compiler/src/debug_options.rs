//! The compiler's own debug options.

use crate::BakeSetting;

utils::debug_options! {
    /// Read every function that may be read baked as this says, whatever its
    /// UiNode's bake switch: `as_set`, each as its switch says; `auto`, as
    /// the cost estimate decides; `always` or `never`. A reader that can only
    /// read an image bakes whatever this says.
    pub BAKES_FORCE: Choice("as_set", "auto", "always", "never") = "bakes.force";
}

/// The debug options a compile reads: a callee is found again, and joins a compile in flight,
/// only under the ones it was made under (`WeakCallees`, `Callee::new`), so switching one
/// recompiles the scenes placed too. A switch during a compile is the one it misses: that compile
/// reads them as they are when it gets to them.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct CompileDebugOptions {
    pub(crate) forced_bakes: Option<BakeSetting>,
}

impl CompileDebugOptions {
    pub(crate) fn current() -> Self {
        Self {
            forced_bakes: forced_bake_setting(),
        }
    }

    /// What a callee's key is completed with, so callees of one key under different options
    /// never share a compile.
    pub(crate) fn key_suffix(self) -> String {
        match self.forced_bakes {
            Some(forced) => format!("/bakes:{forced:?}"),
            None => String::new(),
        }
    }
}

/// What `bakes.force` sets every bake switch to; `None` while each keeps its own.
pub(crate) fn forced_bake_setting() -> Option<BakeSetting> {
    match BAKES_FORCE.choice() {
        Some("auto") => Some(BakeSetting::Auto),
        Some("always") => Some(BakeSetting::Always),
        Some("never") => Some(BakeSetting::Never),
        Some(_) | None => None,
    }
}
