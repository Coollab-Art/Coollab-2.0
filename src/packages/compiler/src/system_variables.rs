//! System-wide blackboard variables that every Coollab graph exposes
//! (`Date`, `Global Time Speed`). Independent of any specific node-graph
//! producer: ISF compilation, Lua/Python nodes, and the test suite's
//! handwritten `graph_tests` all start by calling [`add_system_variables`]
//! so the runtime can find them on the blackboard.

use runtime_desc::prelude::*;
use values::prelude::*;
use variables::prelude::*;

pub fn add_system_variables(graph_desc: &mut RuntimeGraphDesc) {
    graph_desc.add_variable(
        VariableId("/Exposed/date".to_owned()),
        NamedVariable {
            name: "Date".to_owned(),
            value: ValueWithMetadata::Date(DateValue::ZERO, DateMetadata::default()),
        },
    );
    graph_desc.add_variable(
        VariableId("/Exposed/global_time_speed".to_owned()),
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
