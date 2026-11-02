use serde::{Deserialize, Serialize};

/// Who a session of the project is, as collaborators see them: recorded in
/// the document when the session starts, so everyone can tell whose changes,
/// whose session, whatever its random id (`207-Project Document and
/// Sync.md`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Person {
    /// "Jules (laptop)".
    pub name: String,
    /// The machine's id: two sessions of one person on one machine are two
    /// windows.
    pub machine_id: String,
}

/// A session's name: its Loro peer id, drawn at random for each session.
/// What the document records its person under, and what its folder in the
/// project is called.
pub fn session_name(peer: loro::PeerID) -> String {
    format!("{peer:016x}")
}
