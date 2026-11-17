use crate::prelude::ValueMetadata;
use crate::{Archetype, InputSlotContract, OutputSlotContract, Signature};

/// An input as its author declares it: what binds the compiled code, and
/// what only the UI reads.
#[derive(Clone, PartialEq, Debug)]
pub struct InputSlot {
    pub contract: InputSlotContract,
    pub label: Option<String>,
    pub description: Option<String>,
    // TODO(Slots) an `EditingSpec`, grown out of `ValueMetadata`.
    pub editing: Option<ValueMetadata>,
}

/// An output as its author declares it.
#[derive(Clone, PartialEq, Debug)]
pub struct OutputSlot {
    pub contract: OutputSlotContract,
    pub label: Option<String>,
    pub description: Option<String>,
}

/// What a scene takes and gives, in order, as its author declares it. Its
/// [`Signature`] is the part the compiled code depends on.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Interface {
    pub inputs: Vec<InputSlot>,
    pub outputs: Vec<OutputSlot>,
}

impl InputSlot {
    pub fn new(contract: InputSlotContract) -> Self {
        Self {
            contract,
            label: None,
            description: None,
            editing: None,
        }
    }

    /// Falls back to the id.
    pub fn label(&self) -> &str {
        self.label.as_deref().unwrap_or(self.contract.id.as_str())
    }
}

impl OutputSlot {
    pub fn new(contract: OutputSlotContract) -> Self {
        Self {
            contract,
            label: None,
            description: None,
        }
    }
}

impl Interface {
    pub fn signature(&self) -> Signature {
        Signature {
            inputs: self
                .inputs
                .iter()
                .map(|input| input.contract.clone())
                .collect(),
            outputs: self
                .outputs
                .iter()
                .map(|output| output.contract.clone())
                .collect(),
        }
    }

    pub fn archetype(&self) -> Option<Archetype> {
        self.signature().archetype()
    }
}
