use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;

/// What a container passes the bodies it calls besides their positional
/// arguments: its own pins of the inherited roles they read (a scene's
/// render size), and, per callee, which of them fill its role parameters,
/// in order (`248-Scenes Declare Slots.md`).
#[derive(Debug, Clone, Default, Hash, InputPins)]
pub struct ForwardedRoles {
    pub inputs: Vec<UntypedInputPin>,
    /// Indexed like the container's callees; each entry indexes `inputs`.
    pub per_callee: Vec<Vec<usize>>,
}

impl ForwardedRoles {
    /// The arguments `callee`'s role parameters get, after its positional
    /// ones: each a pin of the container's, as its planner lists them
    /// (`Self::argument_pins`).
    pub(crate) fn arguments_of(&self, callee: usize) -> impl Iterator<Item = PlannedArgument> + '_ {
        self.per_callee
            .get(callee)
            .into_iter()
            .flatten()
            .map(|&input| PlannedArgument::Pin(input))
    }

    /// What its pins read, for its container's planner.
    pub(crate) fn argument_pins(&self) -> Vec<Operand> {
        self.inputs.iter().map(|input| input.from).collect()
    }
}
