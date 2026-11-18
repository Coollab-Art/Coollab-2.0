use crate::prelude::ValueMetadata;
use crate::{
    ArchetypePart, Encoding, InheritedRole, InputSlotContract, OutputSlotContract, Role, Signature,
    SlotId, SlotType,
};
use utils::{Result, ResultExt};

/// An input as its author declares it: what binds the compiled code, and
/// what only the UI reads.
#[derive(Clone, PartialEq, Debug)]
pub struct InputSlot {
    pub contract: InputSlotContract,
    pub label: Option<String>,
    pub description: Option<String>,
    // TODO(Slots) an `EditingSpec`, grown out of `ValueMetadata`.
    pub editing_spec: Option<ValueMetadata>,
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
            editing_spec: None,
        }
    }

    /// Falls back to the id.
    pub fn label(&self) -> &str {
        self.label.as_deref().unwrap_or(self.contract.id.as_str())
    }

    /// A scene's input of the inherited `role`, named after it, accepting
    /// the 64-bit form a driver gives.
    pub fn of_inherited_role(role: InheritedRole) -> Result<Self> {
        let id = SlotId::new(role.slot_id())
            .internal_context("an inherited role's slot id is not a valid slot id")?;
        let contract = InputSlotContract::new(id, role.slot_type(), vec![role.driver_encoding()]);
        Ok(Self::new(contract.with_role(Role::Inherited(role))))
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

    /// Falls back to the id.
    pub fn label(&self) -> &str {
        self.label.as_deref().unwrap_or(self.contract.id.as_str())
    }
}

impl Interface {
    /// No input, an image of `image_type` out: produced in `produces`, or in
    /// an encoding known only once it is made.
    pub fn image_generator(image_type: SlotType, produces: Option<Encoding>) -> Result<Self> {
        let output = OutputSlotContract::new(SlotId::new("image")?, image_type, produces)
            .with_role(Role::Archetype(ArchetypePart::GeneratorOutput));
        Ok(Self {
            inputs: Vec::new(),
            outputs: vec![OutputSlot::new(output)],
        })
    }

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

    pub fn input(&self, id: &str) -> Option<&InputSlot> {
        self.inputs
            .iter()
            .find(|input| input.contract.id.as_str() == id)
    }

    /// The input playing `part`; archetype parts are played once at most.
    pub fn input_playing(&self, part: ArchetypePart) -> Option<&InputSlot> {
        self.inputs
            .iter()
            .find(|input| input.contract.role == Some(Role::Archetype(part)))
    }
}
