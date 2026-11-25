//! The runtime's own debug options, which the editor lists after its own.

utils::debug_options! {
    /// Fail every call of a placed scene with a pretend user error: the badge
    /// on the UiNode placing it, the outermost one when scenes are nested.
    pub FAULT_CALL: Toggle = "fault.call_error";
}
