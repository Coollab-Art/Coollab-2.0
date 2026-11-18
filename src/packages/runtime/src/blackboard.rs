use crate::operations::Module;
use utils::Result;
use variables::prelude::*;

/// The blackboard a simulation of `module` steps with: every variable
/// `module` declares, as it declares them.
pub fn seeded_blackboard(module: &Module) -> Result<Blackboard> {
    let mut blackboard = Blackboard::default();
    for (id, variable) in module.all_variables()? {
        blackboard.register(id.clone(), variable.clone());
    }
    Ok(blackboard)
}
