//! The compiler's own debug options.

use crate::BakeSetting;

utils::debug_options! {
    /// Read every function that may be read baked as this says, whatever its
    /// UiNode's bake switch: `as_set`, each as its switch says; `auto`, as
    /// the cost estimate decides; `always` or `never`. A reader that can only
    /// read an image bakes whatever this says.
    /// A scene placed keeps the bakes it compiled with until it compiles again.
    pub BAKES_FORCE: Choice("as_set", "auto", "always", "never") = "bakes.force";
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
