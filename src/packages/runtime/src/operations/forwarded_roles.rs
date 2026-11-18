use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;

/// What a container passes the bodies it calls besides their positional
/// arguments: its own pins of the inherited roles they read (a scene's
/// render size), and, per body, which of them fill its role parameters, in
/// order. Every container's planned calls get them the same way
/// (`Operation::plan`), after what its own plan passes
/// (`249-Role Parameters.md`).
#[derive(Debug, Clone, Default, Hash, InputPins)]
pub struct ForwardedRoles {
    pub inputs: Vec<UntypedInputPin>,
    /// Indexed like the container's bodies (`Callees::body_of`); each entry
    /// indexes `inputs`.
    pub per_body: Vec<Vec<usize>>,
}

impl ForwardedRoles {
    /// The arguments `body`'s role parameters get, after its positional
    /// ones: each a pin of the container's, listed after the `first_pin`
    /// argument pins its own planner lists.
    pub(crate) fn arguments_of(
        &self,
        body: usize,
        first_pin: usize,
    ) -> impl Iterator<Item = PlannedArgument> + '_ {
        self.per_body
            .get(body)
            .into_iter()
            .flatten()
            .map(move |&input| PlannedArgument::Pin(first_pin + input))
    }

    /// What its pins read, for its container's planner.
    pub(crate) fn argument_pins(&self) -> Vec<Operand> {
        self.inputs.iter().map(|input| input.from).collect()
    }
}
