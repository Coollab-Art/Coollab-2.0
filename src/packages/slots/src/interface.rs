use crate::TableRows;
use crate::prelude::Value;
use crate::{
    AcceptedEncodings, Archetype, ArchetypePart, ByDimension, Dimension, Domain, EditingSpec,
    FunctionSlot, InheritedRole, InputContent, InputSlotContract, LeafOutput, LeafType,
    LibraryEntryId, OptionId, OutputContent, OutputSlotContract, ProducedEncoding, Role, Signature,
    SlotId, SlotPath, SoftRange,
};
use std::borrow::Cow;
use std::collections::BTreeMap;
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
    /// What a function input, or a role input, places while nothing is wired into it: a library
    /// entry (`coollab::Disk`), the function it declares, else its type's; or the drawing of the
    /// particles' shape. `None` for any other input of a single value, one of a ValueType no
    /// function stands in for (a role `Number`), and one placing nothing (an ISF's image,
    /// transparent). Outside the contract for the reason `default` is: a project resolves an
    /// entry against the copies it holds.
    pub default_function: Option<DefaultFunction>,
    /// The rows a Table input starts as where nothing is wired into it; `None` for any other
    /// input, and a Table input starting empty. Outside the contract for the reason `default` is.
    pub default_rows: Option<TableRows>,
    /// What a 3D placement reads instead of its label, description, default, identity and
    /// editing, for an input following the dimension whose file writes one of them per dimension
    /// (`PerDimensionOr`): the fields above are what a 2D placement, the default dimension,
    /// reads ([`Self::shown_in`]). `None` where they are the same in both.
    pub in_three_dimensions: Option<Box<DimensionFields>>,
}

/// The fields of an [`InputSlot`] a file may write per dimension but its domain, which its
/// contract's leaves hold per dimension.
#[derive(Clone, PartialEq, Debug)]
pub struct DimensionFields {
    pub label: Option<String>,
    pub description: Option<String>,
    /// Held in its 3D form, as [`InputSlot::default`] is.
    pub default: Option<Value>,
    pub identity: Option<Value>,
    pub editing_spec: EditingSpec,
}

/// The function an input places while nothing is wired into it.
#[derive(Clone, PartialEq, Debug)]
pub enum DefaultFunction {
    /// A library entry.
    Entry(DefaultEntry),
    /// The drawing of the shape the particles a renderer draws carry, fed from the Table wired
    /// into the renderer, so the particles choose it (a Sprites' sprite): nothing while no Table
    /// is wired. See `324-Sprites Draw Any Image.md`.
    ParticlesShape,
}

/// A library entry an input places while nothing is wired into it, and what it sets of that
/// entry's own unwired inputs: a Size over Life's Keyframes, and its keys.
#[derive(Clone, PartialEq, Debug)]
pub struct DefaultEntry {
    pub entry: LibraryEntryId,
    /// By input id, as written: read against the inputs of the function where it is placed (a
    /// value as its ValueType holds it, a Table's rows), which only then are known.
    pub inputs: BTreeMap<SlotId, serde_json::Value>,
}

impl DefaultFunction {
    /// `entry`, its inputs at their own defaults.
    pub fn of_entry(entry: LibraryEntryId) -> Self {
        DefaultFunction::Entry(DefaultEntry {
            entry,
            inputs: BTreeMap::new(),
        })
    }

    /// The library entry it places, if it is one.
    pub fn as_entry(&self) -> Option<&DefaultEntry> {
        match self {
            DefaultFunction::Entry(entry) => Some(entry),
            DefaultFunction::ParticlesShape => None,
        }
    }

    /// For a user, what it places where no library entry names it.
    pub fn label(&self) -> Option<&'static str> {
        match self {
            DefaultFunction::Entry(_) => None,
            DefaultFunction::ParticlesShape => Some("the particles' shape, softened inward"),
        }
    }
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
    /// Whether it draws the particles' shape while nothing feeds it
    /// ([`DefaultFunction::ParticlesShape`]).
    pub fn draws_the_particles_shape(&self) -> bool {
        matches!(self.default_function, Some(DefaultFunction::ParticlesShape))
    }

    /// The library entry it places while nothing is wired into it, if its default function is
    /// one ([`DefaultFunction::as_entry`]).
    pub fn default_entry(&self) -> Option<&LibraryEntryId> {
        Some(&self.default_function.as_ref()?.as_entry()?.entry)
    }

    pub fn new(contract: InputSlotContract) -> Self {
        Self {
            contract,
            label: None,
            description: None,
            default: None,
            identity: None,
            editing_spec: EditingSpec::default(),
            default_function: None,
            default_rows: None,
            in_three_dimensions: None,
        }
    }

    /// It as a placement in `dimension` shows it: its label, description, default, identity and
    /// editing those of `dimension` ([`Self::in_three_dimensions`]), its values still held as
    /// they are (in their 3D form for one following the dimension), its contract unchanged.
    pub fn shown_in(&self, dimension: Dimension) -> Cow<'_, InputSlot> {
        let (Dimension::Three, Some(fields)) = (dimension, &self.in_three_dimensions) else {
            return Cow::Borrowed(self);
        };
        let DimensionFields {
            label,
            description,
            default,
            identity,
            editing_spec,
        } = (**fields).clone();
        Cow::Owned(InputSlot {
            label,
            description,
            default,
            identity,
            editing_spec,
            in_three_dimensions: None,
            ..self.clone()
        })
    }

    /// It as a placement binding `dimension` reads it ([`Self::shown_in`]): for one following the
    /// dimension, its leaf of `dimension` its one, its default and identity projected from their
    /// 3D form (`Value::as_family_member`); itself otherwise.
    pub fn in_dimension(&self, dimension: Dimension) -> Result<InputSlot> {
        let mut slot = self.shown_in(dimension).into_owned();
        let InputContent::Leaf(leaves) = &mut slot.contract.content else {
            return Ok(slot);
        };
        if !leaves.follows_dimension() {
            return Ok(slot);
        }
        let leaf = leaves.get(dimension).clone();
        let value_type = *leaf.slot_type.value_type();
        **leaves = ByDimension::Same(leaf);
        for value in [&mut slot.default, &mut slot.identity]
            .into_iter()
            .flatten()
        {
            *value = value.as_family_member(value_type)?;
        }
        Ok(slot)
    }

    /// The values it can receive: its declared domain, or its ValueType's, as it holds them
    /// (`InputSlotContract::held_value_type`); `None` for an input with none (a colour, an
    /// image).
    pub fn domain(&self) -> Option<Domain> {
        let leaf = self.contract.held_leaf()?;
        leaf.domain
            .or_else(|| Domain::of_value_type(leaf.slot_type.value_type()))
    }

    /// The span its control shows ([`EditingSpec::display_range`]); infinite for an input
    /// holding no leaf.
    pub fn display_range(&self) -> SoftRange {
        match self.contract.held_leaf() {
            Some(leaf) => (self.editing_spec)
                .display_range(self.domain().as_ref(), *leaf.slot_type.value_type()),
            None => SoftRange::default(),
        }
    }

    /// `value` brought into its domain as a value no wire brings is
    /// ([`Domain::default_fit`]), when it is outside it; `None` when it is
    /// inside, holds no number, or the input has no domain. Errors on a
    /// domain holding no value of its ValueType.
    pub fn fitted_if_outside(&self, value: &Value) -> Result<Option<Value>> {
        let Some(domain) = self.domain() else {
            return Ok(None);
        };
        let fit = domain.default_fit(value.value_type())?;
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
        if !dropdown.is_empty() {
            for leaf in self.contract.leaves_mut() {
                leaf.options = OptionId::normalized_distinct(
                    dropdown.iter().map(|option| option.as_string.as_str()),
                    &[],
                );
            }
        }
        Self {
            editing_spec,
            ..self
        }
    }

    pub fn label(&self) -> Cow<'_, str> {
        shown_label(self.label.as_deref(), &self.contract.id)
    }

    /// A scene's input of the inherited `role`, named after it, accepting
    /// the 64-bit form a driver gives.
    pub fn of_inherited_role(role: InheritedRole) -> Self {
        let contract = InputSlotContract::new(
            role.slot_id(),
            role.leaf_type(),
            AcceptedEncodings::only(role.driver_encoding()),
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

    pub fn label(&self) -> Cow<'_, str> {
        shown_label(self.label.as_deref(), &self.contract.id)
    }
}

/// What the user reads a slot as: its declared `label`, else its `id`
/// written as words (`input_image` reads `Input Image`).
pub(crate) fn shown_label<'a>(label: Option<&'a str>, id: &SlotId) -> Cow<'a, str> {
    match label {
        Some(label) => Cow::Borrowed(label),
        None => Cow::Owned(to_title_case(id.as_str())),
    }
}

impl Interface {
    /// No input, an image of `image_type` out, produced as `produces` says.
    pub fn image_generator(image_type: LeafType, produces: ProducedEncoding) -> Result<Self> {
        let leaf = LeafOutput::new(image_type, produces);
        let output = OutputSlotContract::of_leaves(SlotId::new("image")?, ByDimension::Same(leaf))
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

    /// It as a placement in `dimension` shows it, each input [`InputSlot::shown_in`] it; `None`
    /// where that is itself, no input writing a field per dimension.
    pub fn shown_in(&self, dimension: Dimension) -> Option<Interface> {
        let differs = |input: &InputSlot| matches!(input.shown_in(dimension), Cow::Owned(_));
        if !self.inputs.iter().any(differs) {
            return None;
        }
        Some(Interface {
            inputs: (self.inputs.iter())
                .map(|input| input.shown_in(dimension).into_owned())
                .collect(),
            ..self.clone()
        })
    }

    /// Errors on the first slot that breaks a rule a declaration must
    /// follow: its [`Signature`]'s, then its function slots'.
    pub fn verify(&self) -> Result<()> {
        self.signature().verify()?;
        self.verify_function_slots()?;
        self.verify_values()
    }

    /// Errors on an input whose domain holds no value of its ValueType, or whose
    /// default or identity is outside its domain: what any format declares
    /// is refused when its scene is read, never fitted each frame.
    pub fn verify_values(&self) -> Result<()> {
        for input in &self.inputs {
            let (Some(domain), Some(leaf)) = (input.domain(), input.contract.held_leaf()) else {
                continue;
            };
            let in_input = || format!("in input \"{}\"", input.label());
            domain
                .default_fit(*leaf.slot_type.value_type())
                .with_context(in_input)?;
            let in_three_dimensions = input.in_three_dimensions.as_deref();
            let values = [("default", &input.default), ("identity", &input.identity)]
                .into_iter()
                .chain(in_three_dimensions.into_iter().flat_map(|fields| {
                    [("default", &fields.default), ("identity", &fields.identity)]
                }));
            for (what, value) in values {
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
