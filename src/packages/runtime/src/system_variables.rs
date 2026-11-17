//! The system variables the runtime requires on every blackboard. They are the
//! runtime's own execution-model state (`Date` from the wall clock,
//! `Global Time Speed` scaling time advancement), advanced at the start of
//! each step (`Simulation::advance_clocks`) - so their definition lives next to
//! their consumption, and the ID strings are shared via the consts below rather
//! than restated at each use site.

use crate::operations::Module;
use slots::prelude::*;
use utils::Result;
use variables::prelude::*;

pub const DATE_ID: &str = "/Exposed/date";
pub const GLOBAL_TIME_SPEED_ID: &str = "/Exposed/global_time_speed";
/// The global, monotonically-increasing frame counter. `update_frame_index`
/// advances every `FrameIndex` variable, so this one too.
///
/// TODO(Variables) Per-scene-isolated frame counts are a future concern - see
/// `obsidian-vault/Coollab/Frame Index.md`.
pub const FRAME_INDEX_ID: &str = "/Exposed/frame_index";

/// The blackboard a simulation of `module` steps with: the system variables,
/// and every variable `module` declares, as it declares them.
pub fn seeded_blackboard(module: &Module) -> Result<Blackboard> {
    let mut blackboard = system_blackboard();
    for (id, variable) in module.all_variables()? {
        blackboard.register(id.clone(), variable.clone());
    }
    Ok(blackboard)
}

/// A blackboard holding only the system variables, which a step errors
/// without.
pub fn system_blackboard() -> Blackboard {
    let mut blackboard = Blackboard::default();
    register_system_variables(&mut blackboard);
    blackboard
}

fn register_system_variables(store: &mut dyn VariableStore) {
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
            value: ValueWithMetadata::Number(
                NumberValue(1.0),
                NumberMetadata {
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
