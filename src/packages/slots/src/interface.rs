use crate::prelude::Value;
use crate::{
    Accepts, Archetype, ArchetypePart, Domain, EditingSpec, FunctionSlot, InheritedRole, InputContent,
    InputSlotContract, OptionId, OutputContent, OutputSlotContract, Produces, Role, Signature,
    SimpleType, SlotId, SlotPath,
};
use utils::Result;

/// An input as its author declares it: what binds the compiled code, what
/// it receives with nothing set, and what only the UI reads.
#[derive(Clone, PartialEq, Debug)]
pub struct InputSlot {
    pub contract: InputSlotContract,
    pub label: Option<String>,
    pub description: Option<String>,
    /// What it receives where nothing is wired into it and no value is set
    /// on it; `None` for an input only a wire feeds (an image, a Table).
    /// Not in its contract: a value a UI sets, read from the value store, so
    /// changing it recompiles nothing.
    pub default: Option<Value>,
    /// The value at which it leaves what it acts on unchanged (a blur's
    /// radius 0, a gain's 1), its type's when set. Outside the contract for
    /// the reason `default` is: nothing compiled reads it. A number's
    /// control fills from it; a bypass or a fade between scenes will read it.
    pub identity: Option<Value>,
    pub editing_spec: EditingSpec,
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
    /// The functions it calls, each a scene picked when it is placed: no
    /// data it receives, so no pin and no parameter.
    pub functions: Vec<FunctionSlot>,
}

impl InputSlot {
    pub fn new(contract: InputSlotContract) -> Self {
        Self {
            contract,
            label: None,
            description: None,
            default: None,
            identity: None,
            editing_spec: EditingSpec::default(),
        }
    }

    /// The values it can receive: its declared domain, or its kind's; `None`
    /// for an input with none (a colour, an image).
    pub fn domain(&self) -> Option<Domain> {
        let simple = self.contract.simple()?;
        simple
            .domain
            .or_else(|| Domain::of_kind(simple.slot_type.kind()))
    }

    /// `value` brought into its domain, each component as
    /// [`Domain::fitted`] brings it; `None` when it is inside already, or the
    /// input has no domain. Errors on a domain holding no value of its kind.
    pub fn fitted(&self, value: &Value) -> Result<Option<Value>> {
        let Some(domain) = self.domain() else {
            return Ok(None);
        };
        let kind = value.kind();
        let mut fitted = value.clone();
        let mut changed = false;
        if let Some(components) = fitted.float_components_mut() {
            for component in components {
                let inside = domain.fitted(*component, kind)?;
                changed |= inside != *component;
                *component = inside;
            }
        } else if let Some(components) = fitted.integer_components_mut() {
            for component in components {
                let inside = domain.fitted(*component as f64, kind)? as i64;
                changed |= inside != *component;
                *component = inside;
            }
        }
        Ok(changed.then_some(fitted))
    }

    /// Fed where nothing is wired by `default`, edited as `editing_spec`
    /// says. A dropdown's options are also the contract's, their labels
    /// normalized into ids, so the two cannot disagree.
    pub fn with_default(mut self, default: Value, editing_spec: EditingSpec) -> Self {
        let dropdown = editing_spec.options();
        if let (false, Some(simple)) = (dropdown.is_empty(), self.contract.simple_mut()) {
            simple.options = OptionId::normalized_distinct(
                dropdown.iter().map(|option| option.as_string.as_str()),
                &[],
            );
        }
        Self {
            default: Some(default),
            editing_spec,
            ..self
        }
    }

    /// Falls back to the id.
    pub fn label(&self) -> &str {
        self.label.as_deref().unwrap_or(self.contract.id.as_str())
    }

    /// A scene's input of the inherited `role`, named after it, accepting
    /// the 64-bit form a driver gives.
    pub fn of_inherited_role(role: InheritedRole) -> Self {
        let contract = InputSlotContract::new(
            role.slot_id(),
            role.simple_type(),
            Accepts::only(role.driver_encoding()),
        );
        Self::new(contract.with_role(Role::Inherited(role)))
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
    /// No input, an image of `image_type` out, produced as `produces` says.
    pub fn image_generator(image_type: SimpleType, produces: Produces) -> Result<Self> {
        let output = OutputSlotContract::new(SlotId::new("image")?, image_type, produces)
            .with_role(Role::Archetype(ArchetypePart::GeneratorOutput));
        Ok(Self {
            inputs: Vec::new(),
            outputs: vec![OutputSlot::new(output)],
            functions: Vec::new(),
        })
    }

    /// The archetype its slots' parts make, if any: [`Signature::archetype`],
    /// without building the signature.
    pub fn archetype(&self) -> Option<Archetype> {
        let roles = (self.inputs.iter().map(|input| &input.contract.role))
            .chain(self.outputs.iter().map(|output| &output.contract.role));
        let parts: Vec<ArchetypePart> = roles
            .filter_map(|role| match role {
                Some(Role::Archetype(part)) => Some(*part),
                _ => None,
            })
            .collect();
        Archetype::of(&parts)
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

    /// Its inputs but those playing an inherited role, which its caller
    /// fills: those a wire, or a parameter, feeds - in order.
    pub fn positional_inputs(&self) -> impl Iterator<Item = &InputSlot> {
        self.inputs
            .iter()
            .filter(|input| !input.contract.is_inherited())
    }

    /// Errors on the first slot that breaks a rule a declaration must
    /// follow: its [`Signature`]'s, then its function slots'.
    pub fn verify(&self) -> Result<()> {
        self.signature().verify()?;
        self.verify_function_slots()
    }

    /// The input playing `part`; archetype parts are played once at most.
    pub fn input_playing(&self, part: ArchetypePart) -> Option<&InputSlot> {
        self.inputs
            .iter()
            .find(|input| input.contract.role == Some(Role::Archetype(part)))
    }

    /// The output playing `part`; archetype parts are played once at most.
    pub fn output_playing(&self, part: ArchetypePart) -> Option<&OutputSlot> {
        self.outputs
            .iter()
            .find(|output| output.contract.role == Some(Role::Archetype(part)))
    }

    /// The inputs a wire into a scene of its archetype goes into, in its
    /// order (a transition's From then To, never its progress); with no
    /// archetype, every positional input taking a wire, in order.
    pub fn main_inputs(&self) -> Vec<&InputSlot> {
        let parts: &[ArchetypePart] = match self.archetype() {
            Some(Archetype::Generator) => &[],
            Some(Archetype::Modifier) => &[ArchetypePart::ModifierInput],
            Some(Archetype::Renderer) => &[ArchetypePart::RendererInput],
            Some(Archetype::Transition) => {
                &[ArchetypePart::TransitionFrom, ArchetypePart::TransitionTo]
            }
            Some(Archetype::Blend) => &[ArchetypePart::BlendOver, ArchetypePart::BlendUnder],
            Some(Archetype::Analyzer) => &[ArchetypePart::AnalyzerInput],
            Some(Archetype::Sink) => &[ArchetypePart::SinkInput],
            None => {
                return (self.positional_inputs())
                    .filter(|input| input.contract.takes_a_wire())
                    .collect();
            }
        };
        (parts.iter())
            .filter_map(|part| self.input_playing(*part))
            .collect()
    }

    /// The outputs a wire out of a scene of its archetype comes from: the
    /// one playing its output part; with no archetype, every output, in
    /// order.
    pub fn main_outputs(&self) -> Vec<&OutputSlot> {
        match self.archetype() {
            Some(archetype) => (archetype.output_part())
                .and_then(|part| self.output_playing(part))
                .into_iter()
                .collect(),
            None => self.outputs.iter().collect(),
        }
    }

    /// What it declares of its input, or the member of one, at `path`.
    pub fn input_contract_at(&self, path: &SlotPath) -> Option<&InputSlotContract> {
        let mut contract = &self.input(path.slot.as_str())?.contract;
        for id in path.member.ids() {
            let InputContent::Bundle(bundle) = &contract.content else {
                return None;
            };
            contract = bundle.members().iter().find(|member| &member.id == id)?;
        }
        Some(contract)
    }

    /// What it declares of its output, or the member of one, at `path`.
    pub fn output_contract_at(&self, path: &SlotPath) -> Option<&OutputSlotContract> {
        let mut contract = &self
            .outputs
            .iter()
            .find(|output| output.contract.id == path.slot)?
            .contract;
        for id in path.member.ids() {
            let OutputContent::Bundle(bundle) = &contract.content else {
                return None;
            };
            contract = bundle.members().iter().find(|member| &member.id == id)?;
        }
        Some(contract)
    }
}
