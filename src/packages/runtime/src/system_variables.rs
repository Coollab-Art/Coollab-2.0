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
}
