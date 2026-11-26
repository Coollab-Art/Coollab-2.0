use crate::prelude::Value;
use crate::{
    Accepts, Archetype, ArchetypePart, Domain, EditingSpec, FunctionSlot, InheritedRole,
    InputContent, InputSlotContract, OptionId, OutputContent, OutputSlotContract, Produces, Role,
    Signature, SimpleType, SlotId, SlotPath,
};
use std::borrow::Cow;
use utils::{Result, ResultExt, to_title_case, user_error};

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
    /// radius 0, a gain's 1), of its type when set. Outside the contract for
    /// the reason `default` is: nothing compiled reads it.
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

    /// `value` brought into its domain as a value no wire brings is
    /// ([`DomainFit::default_for`]), when it is outside it; `None` when it is
    /// inside, holds no number, or the input has no domain. Errors on a
    /// domain holding no value of its kind.
    pub fn fitted_if_outside(&self, value: &Value) -> Result<Option<Value>> {
        let Some(domain) = self.domain() else {
            return Ok(None);
        };
        let fit = domain.default_fit(value.kind())?;
        // Read every frame: no copy unless a number moves.
        let outside = match (value.float_components(), value.integer_components()) {
            (Some(components), _) => components
                .iter()
                .any(|&number| fit.fitted(number) != number),
            (None, Some(components)) => (components.iter())
                .any(|&number| fit.fitted(number as f64).round() as i64 != number),
            (None, None) => false,
        };
        Ok(if outside { value.fitted(fit) } else { None })
    }

    /// Fed where nothing is wired by `default`, edited as `editing_spec`
    /// says ([`Self::with_editing_spec`]).
    pub fn with_default(self, default: Value, editing_spec: EditingSpec) -> Self {
        Self {
            default: Some(default),
            ..self.with_editing_spec(editing_spec)
        }
    }

    /// Edited as `editing_spec` says. A dropdown's options are also the
    /// contract's, their labels normalized into ids, so the two cannot
    /// disagree.
    pub fn with_editing_spec(mut self, editing_spec: EditingSpec) -> Self {
        let dropdown = editing_spec.options();
        if let (false, Some(simple)) = (dropdown.is_empty(), self.contract.simple_mut()) {
            simple.options = OptionId::normalized_distinct(
                dropdown.iter().map(|option| option.as_string.as_str()),
                &[],
            );
        }
        Self {
            editing_spec,
            ..self
        }
    }

    /// What the user reads it as: its declared label, else its id written as
    /// words (`input_image` reads `Input Image`).
    pub fn label(&self) -> Cow<'_, str> {
        match &self.label {
            Some(label) => Cow::Borrowed(label),
            None => Cow::Owned(to_title_case(self.contract.id.as_str())),
        }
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

    /// What the user reads it as: its declared label, else its id written as
    /// words (`input_image` reads `Input Image`).
    pub fn label(&self) -> Cow<'_, str> {
        match &self.label {
            Some(label) => Cow::Borrowed(label),
            None => Cow::Owned(to_title_case(self.contract.id.as_str())),
        }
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
        self.verify_function_slots()?;
        self.verify_values()
    }

    /// Errors on an input whose domain holds no value of its kind, or whose
    /// default or identity is outside its domain: what any format declares
    /// is refused when its scene is read, never fitted each frame.
    pub fn verify_values(&self) -> Result<()> {
        for input in &self.inputs {
            let (Some(domain), Some(simple)) = (input.domain(), input.contract.simple()) else {
                continue;
            };
            let in_input = || format!("in input \"{}\"", input.label());
            domain
                .default_fit(*simple.slot_type.kind())
                .with_context(in_input)?;
            for (what, value) in [("default", &input.default), ("identity", &input.identity)] {
                let Some(value) = value else {
                    continue;
                };
                if input
                    .fitted_if_outside(value)
                    .with_context(in_input)?
                    .is_some()
                {
                    return Err(user_error!("its {what} is outside its domain")
                        .context(in_input())
                        .fix(format!(
                            "pick a {what} inside its domain, or widen the domain"
                        )));
                }
            }
        }
        Ok(())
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
