//! The runtime's own debug options.

utils::debug_options! {
    /// Fail every call of a placed scene with a pretend user error, located
    /// on every UiNode placing it as a failure inside the scene would be.
    pub FAULT_CALL: Toggle = "fault.call_error";
}
