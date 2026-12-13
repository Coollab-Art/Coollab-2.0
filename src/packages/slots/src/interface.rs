use crate::TableRows;
use crate::prelude::{EnumValue, Value};
use crate::{
    AcceptedEncodings, Archetype, ArchetypePart, ArgumentUse, ByDimension, Dimension, Domain,
    EditingSpec, Encoding, EnumValueBridge, Form, Genericity, InheritedRole, InputContent, InputSlotContract,
    LeafOutput, LeafType, LibraryEntryId, ModifierKind, OptionId, OutputContent, OutputSlotContract,
    ProducedEncoding, Role, Signature, SlotId, SlotPath, SlotType, SoftRange, ValueType, Widget,
};
use std::borrow::Cow;
use std::collections::BTreeMap;
use utils::{OptionExt, Result, ResultExt, to_title_case, user_error};

/// An input as its author declares it: what binds the compiled code, what
/// it receives with nothing set, and what only the UI reads.
#[derive(Clone, PartialEq, Debug)]
pub struct InputSlot {
    pub contract: InputSlotContract,
    /// Its label, description, default, identity and editing: one per dimension for an input
    /// following the dimension, which its file may write per dimension (`read_by_dimension`);
    /// the same in both otherwise. Read with [`Self::fields`].
    pub fields: ByDimension<InputFields>,
    /// What a function input, a picker, or an image read as data places while nothing is wired
    /// into it: a library entry (`coollab::Disk`), the function it declares, else its role's, else
    /// its type's. `None` for a value widget, and a function input placing nothing (an image no
    /// function stands in for, transparent). Outside the contract for the reason `default` is: a
    /// project resolves an entry against the copies it holds.
    pub default_function: Option<DefaultFunction>,
    /// What it shows while nothing is wired into it: a picker of the function it places, or its
    /// type's value widget. A function input's is always a picker; a single value's, where its
    /// file declares it so ([`crate::DeclaredInput::widget`]).
    pub widget: Widget,
    /// The rows a Table input starts as where nothing is wired into it; `None` for any other
    /// input, and a Table input starting empty. Outside the contract for the reason `default` is.
    pub default_rows: Option<TableRows>,
    /// Whether it can take the argument of a function its scene is passed as, where its format
    /// knows better than its contract ([`Self::argument_use`]): a graph's Input crosses its call
    /// as data, while the UiNodes reading it may compute per point. Outside the contract: a
    /// refusal names a UiNode by its label.
    pub argument_use_override: Option<ArgumentUse>,
}

/// What an [`InputSlot`] shows and starts at in one dimension; its domain is its contract's leaf
/// of that dimension's ([`InputSlot::domain`]).
#[derive(Clone, PartialEq, Debug, Default)]
pub struct InputFields {
    pub label: Option<String>,
    pub description: Option<String>,
    /// What it receives where nothing is wired into it and no value is set on it; `None` for an
    /// input only a wire feeds (an image, a Table). Held as a value set on it is
    /// (`InputSlotContract::held_value_type`): in its 3D form for one following the dimension.
    /// Not in its contract: a value a UI sets, read from the value store, so changing it
    /// recompiles nothing.
    pub default: Option<Value>,
    /// The value at which it leaves what it acts on unchanged (a blur's radius 0, a gain's 1),
    /// held as `default` is. Outside the contract for the reason `default` is: nothing compiled
    /// reads it.
    pub identity: Option<Value>,
    pub editing_spec: EditingSpec,
}

/// What an [`OutputSlot`] shows in one dimension.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct OutputFields {
    pub label: Option<String>,
    pub description: Option<String>,
}

/// The function an input places while nothing is wired into it: a library entry, and what it
/// sets of that entry's own unwired inputs - a Size over Life's Keyframes, and its keys; a
/// Sprites' Soft Shape, and the Particle Shape it softens.
#[derive(Clone, PartialEq, Debug)]
pub struct DefaultFunction {
    pub entry: LibraryEntryId,
    /// By input id, as written: read against the inputs of the function where it is placed (a
    /// value as its ValueType holds it, a Table's rows), which only then are known.
    pub inputs: BTreeMap<SlotId, DefaultInput>,
}

/// What a [`DefaultFunction`] sets one of its entry's inputs to.
#[derive(Clone, PartialEq, Debug)]
pub enum DefaultInput {
    /// A value, or a Table's rows, as written.
    Value(serde_json::Value),
    /// A function of its own, placed into it: nested defaults.
    Function(DefaultFunction),
}

impl DefaultFunction {
    /// `entry`, its inputs at their own defaults.
    pub fn of_entry(entry: LibraryEntryId) -> Self {
        Self {
            entry,
            inputs: BTreeMap::new(),
        }
    }

    /// Its entry, then those of the functions nested in it, depth first: what a project holding
    /// its holder needs copies of.
    pub fn entries(&self) -> Box<dyn Iterator<Item = &LibraryEntryId> + '_> {
        let nested = self.inputs.values().flat_map(|input| match input {
            DefaultInput::Function(function) => function.entries(),
            DefaultInput::Value(_) => Box::new(std::iter::empty()),
        });
        Box::new(std::iter::once(&self.entry).chain(nested))
    }

    /// The function it sets its entry's input `id` to, if any.
    pub fn function_set_on(&self, id: &SlotId) -> Option<&DefaultFunction> {
        match self.inputs.get(id)? {
            DefaultInput::Function(function) => Some(function),
            DefaultInput::Value(_) => None,
        }
    }

    /// The values it sets on its entry's inputs, as written, by input.
    pub fn values(&self) -> impl Iterator<Item = (&SlotId, &serde_json::Value)> {
        (self.inputs.iter()).filter_map(|(id, input)| match input {
            DefaultInput::Value(value) => Some((id, value)),
            DefaultInput::Function(_) => None,
        })
    }
}

/// An output as its author declares it.
#[derive(Clone, PartialEq, Debug)]
pub struct OutputSlot {
    pub contract: OutputSlotContract,
    /// Its label and description: one per dimension where its file writes them per dimension,
    /// on an output following the dimension; the same in both otherwise. Read with
    /// [`Self::fields`].
    pub fields: ByDimension<OutputFields>,
}

/// What a scene takes and gives, in order, as its author declares it. Its
/// [`Signature`] is the part the compiled code depends on.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Interface {
    pub inputs: Vec<InputSlot>,
    pub outputs: Vec<OutputSlot>,
}

impl InputSlot {
    /// The library entry it places while nothing is wired into it, if any.
    pub fn default_entry(&self) -> Option<&LibraryEntryId> {
        Some(&self.default_function.as_ref()?.entry)
    }

    pub fn new(contract: InputSlotContract) -> Self {
        let is_function =
            (contract.leaves()).any(|leaf| matches!(leaf.slot_type.form(), Form::Function { .. }));
        Self {
            fields: ByDimension::Same(InputFields::default()),
            default_function: None,
            widget: if is_function {
                Widget::Function
            } else {
                Widget::Value
            },
            default_rows: None,
            argument_use_override: None,
            contract,
        }
    }

    /// Whether it can take the argument of a function its scene is passed as: its format's
    /// override, else what its contract says ([`InputSlotContract::argument_use_by_type`]).
    pub fn argument_use(&self) -> ArgumentUse {
        (self.argument_use_override.clone()).unwrap_or_else(|| self.contract.argument_use_by_type())
    }

    /// An Enum input of `T`'s options, its id `id`, starting at `T`'s default option and edited
    /// as a dropdown of them.
    pub fn of_enum<T: EnumValueBridge>(id: &str) -> Result<Self> {
        let contract = InputSlotContract::new(
            SlotId::new(id)?,
            LeafType::single(ValueType::Enum),
            AcceptedEncodings::only(Encoding::Enum),
        );
        let default = T::default_value()
            .with_internal_context(|| format!("the Enum of the input `{id}` has no option"))?;
        Ok(Self::new(contract).with_default(default, T::editing_spec()))
    }

    /// Its label, description, default, identity and editing in `dimension`.
    pub fn fields(&self, dimension: Dimension) -> &InputFields {
        self.fields.get(dimension)
    }

    /// A value set on it as a file writes one: its payload ([`Value::from_payload`]), an Enum's
    /// option by its id, as an Enum's default is.
    pub fn value_from_written(&self, written: &serde_json::Value) -> Result<Value> {
        let value_type = (self.contract.slot_type().as_leaf())
            .map(|leaf| *leaf.value_type())
            .with_internal_context(|| format!("a value set on '{}', no value", self.contract.id))?;
        if value_type != ValueType::Enum {
            return Value::from_payload(value_type, written);
        }
        let options = self.fields(Dimension::default()).editing_spec.options();
        let option = (written.as_str())
            .and_then(|id| options.iter().find(|option| option.as_string == id))
            .ok_or_else(|| {
                let listed: Vec<&str> = (options.iter())
                    .map(|option| option.as_string.as_str())
                    .collect();
                user_error!("{written} is none of the options of '{}'", self.contract.id)
                    .fix(format!("set one of {}", listed.join(", ")))
            })?;
        Ok(Value::Enum(EnumValue::from_option(option)))
    }

    /// It with `label` and `description`, the same in both dimensions.
    pub fn with_label(mut self, label: Option<String>, description: Option<String>) -> Self {
        for fields in self.fields.iter_mut() {
            fields.label = label.clone();
            fields.description = description.clone();
        }
        self
    }

    /// It as a placement binding `dimension` reads it: its fields `dimension`'s, the same in both;
    /// for one following the dimension, its leaf of `dimension` its one, its default and identity
    /// projected from their 3D form (`Value::as_family_member`).
    pub fn in_dimension(&self, dimension: Dimension) -> Result<InputSlot> {
        let mut slot = InputSlot {
            fields: ByDimension::Same(self.fields(dimension).clone()),
            ..self.clone()
        };
        let InputContent::Leaf(leaves) = &mut slot.contract.content else {
            return Ok(slot);
        };
        if !leaves.follows_dimension() {
            return Ok(slot);
        }
        let leaf = leaves.get(dimension).clone();
        let value_type = *leaf.slot_type.value_type();
        **leaves = ByDimension::Same(leaf);
        for fields in slot.fields.iter_mut() {
            for value in [&mut fields.default, &mut fields.identity]
                .into_iter()
                .flatten()
            {
                *value = value.as_family_member(value_type)?;
            }
        }
        Ok(slot)
    }

    /// The values it can receive in `dimension`: its declared domain there, or its ValueType's;
    /// `None` for an input with none (a colour, an image).
    pub fn domain(&self, dimension: Dimension) -> Option<Domain> {
        let leaf = self.contract.leaf_in(dimension)?;
        leaf.domain
            .or_else(|| Domain::of_value_type(leaf.slot_type.value_type()))
    }

    /// The span its control shows in `dimension` ([`EditingSpec::display_range`]); infinite for an
    /// input holding no leaf.
    pub fn display_range(&self, dimension: Dimension) -> SoftRange {
        match self.contract.leaf_in(dimension) {
            Some(leaf) => (self.fields(dimension).editing_spec).display_range(
                self.domain(dimension).as_ref(),
                *leaf.slot_type.value_type(),
            ),
            None => SoftRange::default(),
        }
    }

    /// `value`, held as a value set on it is (in its 3D form for one following the dimension),
    /// brought into its domain in `dimension` as a value no wire brings is
    /// ([`Domain::default_fit`]), when what `dimension` reads of it is outside it - what it does
    /// not read kept (a 3D value's z in 2D); `None` when it is inside, holds no number, or the
    /// input has no domain. Errors on a domain holding no value of its ValueType.
    pub fn fitted_if_outside(&self, value: &Value, dimension: Dimension) -> Result<Option<Value>> {
        let (Some(domain), Some(leaf)) = (self.domain(dimension), self.contract.leaf_in(dimension))
        else {
            return Ok(None);
        };
        let read = value.as_family_member(*leaf.slot_type.value_type())?;
        let fit = domain.default_fit(read.value_type())?;
        // Read every frame: no copy unless a number moves.
        let outside = match (read.float_components(), read.integer_components()) {
            (Some(components), _) => components
                .iter()
                .any(|&number| fit.fitted(number) != number),
            (None, Some(components)) => (components.iter())
                .any(|&number| fit.fitted(number as f64).round() as i64 != number),
            (None, None) => false,
        };
        if !outside {
            return Ok(None);
        }
        read.fitted(fit)
            .map(|fitted| value.with_family_member_set(&fitted))
            .transpose()
    }

    /// Fed where nothing is wired by `default`, edited as `editing_spec` says, in both dimensions
    /// ([`Self::with_editing_spec`]).
    pub fn with_default(mut self, default: Value, editing_spec: EditingSpec) -> Self {
        for fields in self.fields.iter_mut() {
            fields.default = Some(default.clone());
        }
        self.with_editing_spec(editing_spec)
    }

    /// Left unchanged by `identity` in both dimensions ([`InputFields::identity`]).
    pub fn with_identity(mut self, identity: Option<Value>) -> Self {
        for fields in self.fields.iter_mut() {
            fields.identity = identity.clone();
        }
        self
    }

    /// Edited as `editing_spec` says, in both dimensions. A dropdown's options are also the
    /// contract's, their labels normalized into ids, so the two cannot disagree.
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
        for fields in self.fields.iter_mut() {
            fields.editing_spec = editing_spec.clone();
        }
        self
    }

    /// What its pin reads in `dimension`, empty for a main pin declaring no label
    /// ([`pin_label`]).
    pub fn pin_label(&self, dimension: Dimension) -> Cow<'_, str> {
        pin_label(
            self.fields(dimension).label.as_deref(),
            self.contract.role.as_ref(),
            &self.contract.id,
        )
    }

    /// What names it in words in `dimension`, never empty ([`label`]).
    pub fn label(&self, dimension: Dimension) -> Cow<'_, str> {
        label(
            self.fields(dimension).label.as_deref(),
            self.contract.role.as_ref(),
            &self.contract.id,
        )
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
            fields: ByDimension::Same(OutputFields::default()),
        }
    }

    /// Its label and description in `dimension`.
    pub fn fields(&self, dimension: Dimension) -> &OutputFields {
        self.fields.get(dimension)
    }

    /// It with `label` and `description`, the same in both dimensions.
    pub fn with_label(self, label: Option<String>, description: Option<String>) -> Self {
        Self {
            fields: ByDimension::Same(OutputFields { label, description }),
            ..self
        }
    }

    /// What its pin reads in `dimension`, empty for a main pin declaring no label
    /// ([`pin_label`]).
    pub fn pin_label(&self, dimension: Dimension) -> Cow<'_, str> {
        pin_label(
            self.fields(dimension).label.as_deref(),
            self.contract.role.as_ref(),
            &self.contract.id,
        )
    }

    /// What names it in words in `dimension`, never empty ([`label`]).
    pub fn label(&self, dimension: Dimension) -> Cow<'_, str> {
        label(
            self.fields(dimension).label.as_deref(),
            self.contract.role.as_ref(),
            &self.contract.id,
        )
    }
}

/// What a slot's pin reads: its declared `label`, else the default label of the archetype part
/// it plays (empty for a scene's one main input or output), else its `id` written as words
/// (`input_image` reads `Input Image`).
fn pin_label<'a>(label: Option<&'a str>, role: Option<&Role>, id: &SlotId) -> Cow<'a, str> {
    match (label, role) {
        (Some(label), _) => Cow::Borrowed(label),
        (None, Some(Role::Archetype(part))) => Cow::Borrowed(part.default_label()),
        (None, _) => Cow::Owned(to_title_case(id.as_str())),
    }
}

/// What names a slot in words - an Inspector row, an error: its [`pin_label`], or its archetype
/// part's generic name where that is empty ("Output").
fn label<'a>(label: Option<&'a str>, role: Option<&Role>, id: &SlotId) -> Cow<'a, str> {
    match (pin_label(label, role, id), role) {
        (pin, Some(Role::Archetype(part))) if pin.is_empty() => Cow::Borrowed(part.generic_name()),
        (pin, _) => pin,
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

    /// What a modifier does to its subject, told by the types of its subject and its result: a
    /// non-image into an image renders it, an image into a non-image analyzes it, anything else -
    /// the same type in and out, a generic subject - modifies it. `None` for a scene of another
    /// archetype.
    pub fn modifier_kind(&self) -> Option<ModifierKind> {
        if self.archetype() != Some(Archetype::Modifier) {
            return None;
        }
        let subject = self.input_playing(ArchetypePart::ModifierInput)?;
        let result = self.output_playing(ArchetypePart::ModifierOutput)?;
        let (subject_type, result_type) =
            (subject.contract.slot_type(), result.contract.slot_type());
        let is_generic = matches!(subject.contract.generic, Some(Genericity::Parameter(_)));
        if is_generic || subject_type == result_type {
            return Some(ModifierKind::Modifies);
        }
        // A single value is lifted onto the function wired into it, and its result with it.
        let lifted = subject_type.single_value_type().is_some();
        Some(
            match (
                is_image(&subject_type, lifted),
                is_image(&result_type, lifted),
            ) {
                (false, true) => ModifierKind::Renders,
                (true, false) => ModifierKind::Analyzes,
                (true, true) | (false, false) => ModifierKind::Modifies,
            },
        )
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

    /// Its inputs of an image's size a wire or a value feeds, which a function baked for another
    /// of its inputs may take its resolution from (`ResolutionSource::FromInput`).
    pub fn image_size_inputs(&self) -> Vec<SlotId> {
        let image_size = SlotType::Leaf(LeafType::single(ValueType::ImageSize));
        (self.positional_inputs())
            .filter(|input| input.contract.slot_type() == image_size)
            .map(|input| input.contract.id.clone())
            .collect()
    }

    /// Its inputs but those playing an inherited role, which its caller
    /// fills: those a wire, or a parameter, feeds - in order.
    pub fn positional_inputs(&self) -> impl Iterator<Item = &InputSlot> {
        self.inputs
            .iter()
            .filter(|input| !input.contract.is_inherited())
    }

    /// Errors on the first slot that breaks a rule a declaration must
    /// follow: its [`Signature`]'s, then its inputs called on rows'.
    pub fn verify(&self) -> Result<()> {
        self.signature().verify()?;
        self.verify_inputs_called_on_rows()?;
        self.verify_values()
    }

    /// Errors on an input whose editing spec its ValueType's widget cannot follow
    /// ([`EditingSpec::verify_for`]), whose domain holds no value of its ValueType, or whose
    /// default or identity is outside its domain, in each dimension it follows: what any format
    /// declares is refused when its scene is read, never fitted each frame.
    pub fn verify_values(&self) -> Result<()> {
        for input in &self.inputs {
            let follows = input.contract.follows_dimension();
            let dimensions: &[Dimension] = if follows {
                &[Dimension::Two, Dimension::Three]
            } else {
                &[Dimension::Two]
            };
            for &dimension in dimensions {
                let Some(leaf) = input.contract.leaf_in(dimension) else {
                    continue;
                };
                let in_input = || {
                    let label = input.label(dimension);
                    if follows {
                        format!("in input \"{label}\", in {}", dimension.label())
                    } else {
                        format!("in input \"{label}\"")
                    }
                };
                let fields = input.fields(dimension);
                (fields.editing_spec)
                    .verify_for(*leaf.slot_type.value_type())
                    .with_context(in_input)?;
                let Some(domain) = input.domain(dimension) else {
                    continue;
                };
                domain
                    .default_fit(*leaf.slot_type.value_type())
                    .with_context(in_input)?;
                for (what, value) in [("default", &fields.default), ("identity", &fields.identity)]
                {
                    let Some(value) = value else {
                        continue;
                    };
                    if input
                        .fitted_if_outside(value, dimension)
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
            Some(Archetype::Transition) => {
                &[ArchetypePart::TransitionFrom, ArchetypePart::TransitionTo]
            }
            Some(Archetype::Blend) => &[ArchetypePart::BlendOver, ArchetypePart::BlendUnder],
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

/// Whether a value of `slot_type` is an image to [`Interface::modifier_kind`]: a function of a 2D
/// position to a colour or to a number - a distance, a shape's, excepted -, or, `lifted`, a single
/// one of those values, a function of a 2D position once lifted.
fn is_image(slot_type: &SlotType, lifted: bool) -> bool {
    let SlotType::Leaf(leaf) = slot_type else {
        return false;
    };
    let value_type = *leaf.value_type();
    let of_an_image = value_type.is_color()
        || (value_type.is_scalar_number() && value_type != ValueType::SignedDistance);
    let over_points = leaf.is_function_of_a_position_2d()
        || (lifted && slot_type.single_value_type().is_some());
    of_an_image && over_points
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::NumberValue;
    use crate::{Bound, Encoding, LeafInput, PerDimension, ReadPoint, ValueType};

    /// A default is checked against its own dimension's domain, never the other's.
    #[test]
    fn a_default_is_checked_against_the_domain_of_its_dimension() {
        let leaf = |domain| LeafInput {
            slot_type: LeafType::single(ValueType::Number),
            encodings: AcceptedEncodings::only(Encoding::of_cpu_value(ValueType::Number).unwrap()),
            storage: None,
            same_encoding_as: None,
            domain: Some(domain),
            options: Vec::new(),
            code_encoding: None,
            read_point: ReadPoint::ItsPoint,
        };
        let negative = Domain::new(Bound::Unbounded, Bound::inclusive(0.0)).unwrap();
        let contract = InputSlotContract::of_leaves(
            SlotId::new("pull").unwrap(),
            ByDimension::Each(PerDimension {
                two: leaf(negative),
                three: leaf(Domain::NON_NEGATIVE),
            }),
        );
        let interface = |default_in_two: f64| {
            let fields = |default: f64| InputFields {
                default: Some(Value::Number(NumberValue(default))),
                ..InputFields::default()
            };
            let input = InputSlot {
                fields: ByDimension::Each(PerDimension {
                    two: fields(default_in_two),
                    three: fields(1.0),
                }),
                ..InputSlot::new(contract.clone())
            };
            Interface {
                inputs: vec![input],
                ..Interface::default()
            }
        };
        interface(-1.0).verify_values().unwrap();
        assert!(interface(1.0).verify_values().is_err());
    }

    /// A modifier of a `subject` into a `result`.
    fn modifier(subject: LeafType, result: LeafType) -> Interface {
        let encoding = AcceptedEncodings::only(Encoding::Number);
        let input = InputSlotContract::new(SlotId::new("subject").unwrap(), subject, encoding)
            .with_role(Role::Archetype(ArchetypePart::ModifierInput));
        let output = OutputSlotContract::new(
            SlotId::new("main").unwrap(),
            result,
            ProducedEncoding::AtRuntime,
        )
        .with_role(Role::Archetype(ArchetypePart::ModifierOutput));
        Interface {
            inputs: vec![InputSlot::new(input)],
            outputs: vec![OutputSlot::new(output)],
        }
    }

    /// A shape's distance into its coverage renders it, as a shape into a colour does; an image
    /// into a number analyzes it; a colour into a colour, a number into a colour (a ramp) modify.
    #[test]
    fn a_modifier_renders_or_analyzes_by_its_types() {
        let single = LeafType::single;
        let image = LeafType::function_of_a_position_2d;
        let kind = |subject, result| modifier(subject, result).modifier_kind();
        let renders = Some(ModifierKind::Renders);
        assert_eq!(
            kind(single(ValueType::SignedDistance), single(ValueType::Opacity)),
            renders
        );
        assert_eq!(
            kind(image(ValueType::SignedDistance), image(ValueType::Color)),
            renders
        );
        assert_eq!(
            kind(image(ValueType::Color), single(ValueType::Number)),
            Some(ModifierKind::Analyzes)
        );
        let modifies = Some(ModifierKind::Modifies);
        assert_eq!(
            kind(single(ValueType::Color), single(ValueType::Color)),
            modifies
        );
        assert_eq!(
            kind(single(ValueType::Number), single(ValueType::Color)),
            modifies
        );
        assert_eq!(
            kind(single(ValueType::SignedDistance), single(ValueType::SignedDistance)),
            modifies
        );
    }

    #[test]
    fn a_main_pin_reads_its_role_where_no_label_is_declared() {
        let main = SlotId::new("main").unwrap();
        let output = Role::Archetype(ArchetypePart::ModifierOutput);
        let over = Role::Archetype(ArchetypePart::BlendOver);
        // A scene's one main output reads nothing on its pin, "Output" in words.
        assert_eq!(pin_label(None, Some(&output), &main), "");
        assert_eq!(label(None, Some(&output), &main), "Output");
        // A pair's pin reads its word, whatever its id.
        assert_eq!(pin_label(None, Some(&over), &main), "Over");
        assert_eq!(label(None, Some(&over), &main), "Over");
        // A declared label wins: a user's own scene keeps its Output's name.
        assert_eq!(pin_label(Some("Mask"), Some(&output), &main), "Mask");
        // A pin playing no archetype part reads its id.
        let radius = SlotId::new("inner_radius").unwrap();
        assert_eq!(pin_label(None, Some(&Role::Seed), &radius), "Inner Radius");
        assert_eq!(label(None, None, &radius), "Inner Radius");
    }
}
