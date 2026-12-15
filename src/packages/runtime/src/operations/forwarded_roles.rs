use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;

/// What a container passes the bodies it calls besides their positional
/// arguments: its own pins of the inherited roles they read (a scene's
/// render size), one per part of a role whose value is a Bundle (the audio),
/// and, per body, which of them fill its role parameters, in order. Every container's planned calls get them the same way
/// (`Operation::plan`), after what its own plan passes
/// (`249-Role Parameters.md`, `250-Clock Roles.md`).
#[derive(Debug, Clone, Default, Hash, InputPins)]
pub struct ForwardedRoles {
    pub inputs: Vec<UntypedInputPin>,
    /// Indexed like the container's bodies (`CallIndex::body`); each entry
    /// indexes `inputs`.
    pub per_body: Vec<Vec<usize>>,
}

impl ForwardedRoles {
    /// The arguments `body`'s role parameters get, after its positional
    /// ones: each a pin of the container's, listed after the
    /// `planner_pin_count` argument pins its own planner lists.
    pub(crate) fn arguments_of(
        &self,
        body: usize,
        planner_pin_count: usize,
    ) -> Result<impl Iterator<Item = PlannedArgument> + '_> {
        let inputs = self.per_body.get(body).with_internal_context(|| {
            format!(
                "a container forwards the roles of {} bodies, not of its body {body}",
                self.per_body.len()
            )
        })?;
        Ok(inputs
            .iter()
            .map(move |&input| PlannedArgument::Pin(planner_pin_count + input)))
    }

    /// What its pins read, for its container's planner.
    pub(crate) fn argument_pins(&self) -> Vec<Operand> {
        self.inputs.iter().map(|input| input.from).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A body called N times is one body: every call gets its role pins,
    /// listed after the ones the container's planner passes.
    #[test]
    fn every_call_of_a_repeated_body_gets_its_roles_after_the_planner_pins() {
        let roles = ForwardedRoles {
            inputs: vec![UntypedInputPin {
                from: Operand::Parameter(0),
            }],
            per_body: vec![vec![0]],
        };
        let row_body = ExecutableBuilder::new()
            .add(DataFunctionCode::default())
            .unwrap();
        for row in 0..3u64 {
            let call = CallIndex::Keyed(Key::of(&row));
            let body = call.body(&Callees::Repeated(row_body)).unwrap();
            let arguments: Vec<_> = roles.arguments_of(body, 2).unwrap().collect();
            assert!(
                matches!(arguments[..], [PlannedArgument::Pin(2)]),
                "{arguments:?}"
            );
        }
        assert!(roles.arguments_of(1, 0).is_err());
    }
}
