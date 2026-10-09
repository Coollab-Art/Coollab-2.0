use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// How important a task is, relative to every other task. Task types are an
/// open set, so this is a closed set of families rather than a rank per type.
///
/// Pick the family of an *instance* with the first "yes", in this order:
///
/// 1. Is someone blocked on the result right now - a caller awaiting it, or
///    the UI showing something stale until it lands? [`Family::Awaited`]
///    (the preview's compile, a command's late answer, the file picker).
/// 2. Did the user or an agent explicitly ask for it? [`Family::Requested`]
///    (an export).
/// 3. Does it change what is on screen right now? [`Family::Visible`] (an
///    on-screen thumbnail, warming up the shown graph, reloading a file the
///    preview uses).
/// 4. Otherwise [`Family::Background`] (an off-screen thumbnail, pre-compiling
///    the library, autosave, reloading a file nothing shows).
///
/// Each question is about a fact of the instance, so the same task type can
/// land in different families, and a handle re-declares its family when the
/// answer changes (a thumbnail scrolling into view). Within a family, tasks
/// run in the order they became ready. Declared in ascending order so the
/// derived `Ord` is "more important".
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
pub enum Family {
    Background,
    Visible,
    Requested,
    Awaited,
}

impl Family {
    pub const ALL: [Family; 4] = [
        Family::Background,
        Family::Visible,
        Family::Requested,
        Family::Awaited,
    ];
}
