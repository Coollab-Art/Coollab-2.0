//! System-wide blackboard variables that every Coollab graph exposes
//! (`Date`, `Global Time Speed`). Independent of any specific node-graph
//! producer: ISF compilation, Lua/Python nodes, and the test suite's
//! handwritten `graph_tests` all start by calling [`add_system_variables`]
//! so the runtime can find them on the blackboard.

use runtime_desc::prelude::*;
use variables::prelude::*;

/// Add the global system variables (`Date`, `global_time_speed`) that the
/// runtime expects on every graph it executes.
pub fn add_system_variables(graph_desc: &mut RuntimeGraphDesc) {
    graph_desc.add_variable(
        VariableId("/Exposed/date".to_owned()),
        NamedVariable {
            name: "Date".to_owned(),
            variable: Variable::Date(DateData::ZERO, DateMetadata::default()),
        },
    );
    graph_desc.add_variable(
        VariableId("/Exposed/global_time_speed".to_owned()),
        NamedVariable {
            name: "Global Time Speed".to_owned(),
            variable: Variable::Float(
                FloatData(1.0),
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
