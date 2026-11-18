use crate::prelude::ValueMetadata;
use crate::{
    ArchetypePart, BoolWidth, Encoding, FloatWidth, InputSlotContract, IntWidth, NormalizedWidth,
    OutputSlotContract, Role, Signature, SlotId, SlotType, TimeEncoding,
};
use utils::Result;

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
    /// the 64-bit form a driver gives. `None` for a local role.
    pub fn of_inherited_role(role: Role) -> Option<Self> {
        let encoding = match role {
            Role::CurrentTime => Encoding::TimePoint(TimeEncoding::NanosecondsI64),
            Role::FrameDelta => Encoding::Duration(TimeEncoding::NanosecondsI64),
            Role::FrameIndex => Encoding::Integer(IntWidth::I64),
            Role::FrameRate => Encoding::Frequency(FloatWidth::F64),
            Role::TimeJump => Encoding::Event(BoolWidth::Native),
            Role::CurrentDate => Encoding::Date,
            Role::RenderSize { .. } => Encoding::ImageSize(IntWidth::I64),
            Role::TickProgress => Encoding::Normalized(NormalizedWidth::F64),
            Role::Seed
            | Role::Mask
            | Role::Intensity
            | Role::RequestExit
            | Role::Finished
            | Role::SurfaceNormal
            | Role::MotionVectors
            | Role::Archetype(_) => return None,
        };
        let id = SlotId::new(role.inherited_slot_id()?).ok()?;
        let contract = InputSlotContract::new(id, role.inherited_type()?, vec![encoding]);
        Some(Self::new(contract.with_role(role)))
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
