//! The system variables the runtime requires on every blackboard. They are the
//! runtime's own execution-model state (`Date` from the wall clock,
//! `Global Time Speed` scaling time advancement), read each frame by
//! `Runtime::update_time` / `update_date` - so their definition lives next to
//! their consumption, and the ID strings are shared via the consts below rather
//! than restated at each use site.

use values::prelude::*;
use variables::prelude::*;

pub const DATE_ID: &str = "/Exposed/date";
pub const GLOBAL_TIME_SPEED_ID: &str = "/Exposed/global_time_speed";
/// The global, monotonically-increasing frame counter. `update_frame_index`
/// advances every `FrameIndex` variable, so this one too. A state's past is
/// counted in steps instead (`227-State Node.md`). TODO: Per-scene-isolated frame counts are a future
/// concern - see `obsidian-vault/Coollab/Frame Index.md`.
pub const FRAME_INDEX_ID: &str = "/Exposed/frame_index";

/// Register the system variables on a blackboard. The blackboard owner calls
/// this before seeding the graph's own declared variables; the runtime panics
/// at render time if they are missing.
pub fn register_system_variables(store: &mut dyn VariableStore) {
    store.register(
        VariableId(DATE_ID.to_owned()),
        NamedVariable {
            name: "Date".to_owned(),
            value: ValueWithMetadata::Date(DateValue::ZERO, DateMetadata::default()),
        },
    );
    store.register(
        VariableId(GLOBAL_TIME_SPEED_ID.to_owned()),
        NamedVariable {
            name: "Global Time Speed".to_owned(),
            value: ValueWithMetadata::Float(
                FloatValue(1.0),
                FloatMetadata {
                    default: 1.0,
                    identity: None,
                    min: Some(0.0),
                    max: Some(100.0),
                    steps: None,
                },
            ),
        },
    );
    store.register(
        VariableId(FRAME_INDEX_ID.to_owned()),
        NamedVariable {
            name: "Frame Index".to_owned(),
            value: ValueWithMetadata::FrameIndex(
                FrameIndexValue::ZERO,
                FrameIndexMetadata::default(),
            ),
        },
    );
}
