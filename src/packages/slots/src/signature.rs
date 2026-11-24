use crate::slot_type::{SlotTree, Split, for_each_leaf};
use crate::value::Value;
use crate::{
    Accepts, AlphaEncoding, AlphaRemoval, Archetype, ArchetypePart, Bundle, ColorProduces, Domain,
    Encoding, InheritedRole, Member, MemberPath, OptionId, Produced, Produces, Role, Shape, Side,
    SimpleType, SlotId, SlotType, TypeKind,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use utils::{Result, ResultExt, first_duplicate, user_error};

/// The part of an input the compiled code depends on: what changes what the
/// function receives or how it behaves. Its label and editing hints are for the
/// UI only, and live beside it.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct InputSlotContract {
    pub id: SlotId,
    pub role: Option<Role>,
    /// No condition means always used.
    pub used_when: Option<Condition>,
    /// The value shapes the code, so it is part of the function's content id
    /// and changing it recompiles.
    pub compile_time: bool,
    /// Bound, at each placement, to the type of what is wired into it, a
    /// subtype of its declared one - which a Table of no column makes "any
    /// Table" - rather than read as its declared type: a Sort takes every
    /// Table whole, its extra columns included, and an output the same as it
    /// (`OutputContent::SameAs`) gives them back. Its declared members still
    /// accept what they list; the others take what arrives. A simple input
    /// is generic only as "any colour", declared light and bound to the
    /// colour kind wired into it: a blur of a display colour gives one, of
    /// light light. See [`BoundTypes`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub generic: bool,
    #[serde(default, skip_serializing_if = "Feeding::takes_a_wire")]
    pub feeding: Feeding,
    pub content: InputContent,
}

/// What may feed an input.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
pub enum Feeding {
    /// A wire, or else a value set on it.
    #[default]
    WireOrValue,
    /// Only a value set on it: a wire into it is refused
    /// (`Interface::placement`, `plug`). A Value UiNode's value, an Input
    /// UiNode's default.
    ValueOnly,
}

impl Feeding {
    pub fn takes_a_wire(&self) -> bool {
        match self {
            Feeding::WireOrValue => true,
            Feeding::ValueOnly => false,
        }
    }
}

/// What an input receives: values of one simple type, or a Bundle whose
/// members are inputs of their own.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum InputContent {
    Simple(Box<SimpleInput>),
    Bundle(BundleContract<InputSlotContract>),
}

#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct SimpleInput {
    pub slot_type: SimpleType,
    /// Best first.
    pub accepts: Accepts,
    /// The input whose encoding this one shares, the earliest in their
    /// lists (a blend's two layers): the compiler converts an image arriving
    /// here to what that one receives, which must be known when compiling.
    pub same_encoding_as: Option<SlotId>,
    /// Values outside it are never received.
    pub domain: Option<Domain>,
    /// An Enum's options, which are the slot's rather than its type's: they
    /// vary per slot, as a domain does. Empty for any other kind.
    pub options: Vec<OptionId>,
}

/// The part of an output the compiled code depends on.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct OutputSlotContract {
    pub id: SlotId,
    pub role: Option<Role>,
    pub content: OutputContent,
}

/// What an output gives: values of one simple type, a Bundle whose members
/// are outputs of their own, or what generic inputs received - one of them
/// as it is, or the columns of a second added to the first.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum OutputContent {
    Simple(SimpleOutput),
    Bundle(BundleContract<OutputSlotContract>),
    SameAs(SameAsInput),
    ColumnsAdded(ColumnsAdded),
    KindOf(KindOf),
}

/// An output of the type a generic input is bound to, each of its parts
/// produced as that input received the same part (`Produces::SameAs`): a
/// Sort's Table, reordered.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct SameAsInput {
    pub input: SlotId,
    /// That input's declared type, which it is known as until a placement
    /// binds it.
    pub declared: SlotType,
}

/// An output of the Table the generic input `base` is bound to, the
/// columns of the one `columns_from` is bound to beside its own, one of the
/// same id replacing its own (`SlotType::with_columns_of`): an Add columns'
/// Table. Each of its parts is produced as the input it comes from received
/// it.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct ColumnsAdded {
    pub base: SameAsInput,
    pub columns_from: SameAsInput,
    /// The two declared types merged, which it is known as until a
    /// placement binds them.
    pub declared: SlotType,
}

/// An image of the colour kind the generic "any colour" input `input` is
/// bound to, of its own shape and alpha, in whatever encoding its data
/// carries (`Produces::AtRuntime`) rather than the one `input` received: a
/// graph scene's image Output fed from its image Input through UiNodes that
/// may convert what they pass on.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct KindOf {
    pub input: SlotId,
    /// Its type until a placement binds `input`: an image of `Radiance`,
    /// the widest colour kind.
    pub declared: SimpleType,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct SimpleOutput {
    pub slot_type: SimpleType,
    /// `AtRuntime` when known only from the data (`LoadImage` of a file of
    /// unknown colour space): the data carries it, and a conversion reads it
    /// at runtime.
    pub produces: Produces,
    /// Values outside it are never produced.
    pub domain: Option<Domain>,
    /// An Enum's options; empty for any other kind.
    pub options: Vec<OptionId>,
}

/// A Bundle slot: its members, slots of the same direction, verified as a
/// Bundle when built (`Bundle::new`).
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(bound(deserialize = "Slot: SlotContract + Deserialize<'de>"))]
#[serde(try_from = "BundleContractParts<Slot>")]
pub struct BundleContract<Slot> {
    members: Vec<Slot>,
    shared_extent: bool,
    optional: bool,
}

/// What every slot contract says of itself: what a Bundle needs of a member.
pub trait SlotContract {
    fn id(&self) -> &SlotId;
    fn role(&self) -> Option<&Role>;
    fn slot_type(&self) -> SlotType;
}

/// When an input is used, read from another input's value.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Condition {
    IsTrue(SlotId),
    IsOneOf {
        slot: SlotId,
        options: Vec<OptionId>,
    },
    /// Used when any of them holds: a particle rule's input feeding two roles is used while
    /// either is driven.
    AnyOf(Vec<Condition>),
    /// Used when all of them hold: a particle rule's hand-written condition and the one derived
    /// from its code.
    AllOf(Vec<Condition>),
}

/// What a function takes and gives, in order. Its slots' ids are unique
/// across inputs and outputs. Declarations are user errors when they fail
/// [`Self::verify`]; a caller declaring its own DataNodes re-classifies them as
/// internal.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
pub struct Signature {
    pub inputs: Vec<InputSlotContract>,
    pub outputs: Vec<OutputSlotContract>,
}

impl InputSlotContract {
    /// An input of `slot_type` accepting `accepts`, best first, with no role,
    /// domain or condition.
    pub fn new(id: SlotId, slot_type: SimpleType, accepts: Accepts) -> Self {
        Self::with_content(
            id,
            InputContent::Simple(Box::new(SimpleInput {
                slot_type,
                accepts,
                same_encoding_as: None,
                domain: None,
                options: Vec::new(),
            })),
        )
    }

    /// A Bundle input of `members`.
    pub fn bundle(id: SlotId, members: BundleContract<InputSlotContract>) -> Self {
        Self::with_content(id, InputContent::Bundle(members))
    }

    fn with_content(id: SlotId, content: InputContent) -> Self {
        Self {
            id,
            role: None,
            used_when: None,
            compile_time: false,
            generic: false,
            feeding: Feeding::WireOrValue,
            content,
        }
    }

    /// Whether a wire may feed it: not one only a value set on it feeds
    /// ([`Feeding::ValueOnly`]), nor a compile-time one, whose value is baked
    /// into the code - a wire's is known only as it runs.
    pub fn takes_a_wire(&self) -> bool {
        self.feeding.takes_a_wire() && !self.compile_time
    }

    /// Fed by no wire, only by a value set on it ([`Feeding::ValueOnly`]).
    pub fn value_only(self) -> Self {
        Self {
            feeding: Feeding::ValueOnly,
            ..self
        }
    }

    pub fn with_role(self, role: Role) -> Self {
        Self {
            role: Some(role),
            ..self
        }
    }

    /// Made [`generic`](Self::generic): its declared type is a bound.
    pub fn generic(self) -> Self {
        Self {
            generic: true,
            ..self
        }
    }

    /// Whether it plays an inherited role: its caller fills it, never a
    /// wire or a parameter.
    pub fn is_inherited(&self) -> bool {
        self.role.as_ref().is_some_and(Role::is_inherited)
    }

    /// What a Bundle member standing for it is matched by, at the type
    /// `slot_type` it takes (its bound one, for a generic input).
    pub fn as_member(&self, slot_type: SlotType) -> Member {
        Member {
            id: self.id.clone(),
            slot_type,
            role: self.role.clone(),
        }
    }

    /// `None` for a Bundle.
    pub fn simple(&self) -> Option<&SimpleInput> {
        match &self.content {
            InputContent::Simple(simple) => Some(simple.as_ref()),
            InputContent::Bundle(_) => None,
        }
    }

    /// `None` for a Bundle.
    pub fn simple_mut(&mut self) -> Option<&mut SimpleInput> {
        match &mut self.content {
            InputContent::Simple(simple) => Some(simple.as_mut()),
            InputContent::Bundle(_) => None,
        }
    }

    /// Derived from its content: a Bundle's from its members.
    // TODO(Slots) built anew on each call, a Bundle's from each of its
    // members, and the editor calls it per pin per frame (`Family::of`):
    // build it once per contract if it ever costs.
    pub fn slot_type(&self) -> SlotType {
        match &self.content {
            InputContent::Simple(simple) => SlotType::Simple(simple.slot_type.clone()),
            InputContent::Bundle(bundle) => bundle.slot_type(),
        }
    }

    /// What each of its simple parts accepts, in the order and with the paths
    /// of `SlotType::leaves`: itself when simple.
    pub fn leaf_accepts(&self) -> Vec<(MemberPath, Accepts)> {
        let mut leaves = Vec::new();
        for_each_leaf(self, &mut |ids, simple: &SimpleInput, _| {
            leaves.push((MemberPath::from_ids(ids), simple.accepts.clone()));
        });
        leaves
    }
}

impl SlotTree for InputSlotContract {
    type Leaf = SimpleInput;
    type Member = InputSlotContract;
    fn split(&self) -> Split<'_, Self> {
        match &self.content {
            InputContent::Simple(simple) => Split::Leaf(simple.as_ref()),
            InputContent::Bundle(bundle) => Split::Bundle {
                members: &bundle.members,
                optional: bundle.optional,
            },
        }
    }
    fn member(member: &Self) -> (&SlotId, &Self) {
        (&member.id, member)
    }
}

impl SlotContract for InputSlotContract {
    fn id(&self) -> &SlotId {
        &self.id
    }
    fn role(&self) -> Option<&Role> {
        self.role.as_ref()
    }
    fn slot_type(&self) -> SlotType {
        InputSlotContract::slot_type(self)
    }
}

impl OutputSlotContract {
    pub fn new(id: SlotId, slot_type: SimpleType, produces: Produces) -> Self {
        Self {
            id,
            role: None,
            content: OutputContent::Simple(SimpleOutput {
                slot_type,
                produces,
                domain: None,
                options: Vec::new(),
            }),
        }
    }

    /// A column of a Table, of `slot_type`, `produces` as it says: never negative when it is
    /// stored unsigned (an `element_id`), which an unsigned encoding declares.
    pub fn column(id: SlotId, slot_type: SimpleType, produces: Produces) -> Self {
        let unsigned = matches!(produces, Produces::Fixed(encoding) if encoding.is_unsigned());
        let mut contract = Self::new(id, slot_type, produces);
        if let (true, OutputContent::Simple(simple)) = (unsigned, &mut contract.content) {
            simple.domain = Some(Domain::NON_NEGATIVE);
        }
        contract
    }

    /// A Bundle output of `members`.
    pub fn bundle(id: SlotId, members: BundleContract<OutputSlotContract>) -> Self {
        Self {
            id,
            role: None,
            content: OutputContent::Bundle(members),
        }
    }

    /// An output of what the generic `input` received.
    pub fn same_as(id: SlotId, input: &InputSlotContract) -> Self {
        Self {
            id,
            role: None,
            content: OutputContent::SameAs(SameAsInput {
                input: input.id.clone(),
                declared: input.slot_type(),
            }),
        }
    }

    /// An output of the Table the generic `base` received, the columns of
    /// the one the generic `columns_from` received added to it. A user error
    /// when either is declared no Table.
    pub fn columns_added(
        id: SlotId,
        base: &InputSlotContract,
        columns_from: &InputSlotContract,
    ) -> Result<Self> {
        let same_as = |input: &InputSlotContract| SameAsInput {
            input: input.id.clone(),
            declared: input.slot_type(),
        };
        let (base, columns_from) = (same_as(base), same_as(columns_from));
        Ok(Self {
            id,
            role: None,
            content: OutputContent::ColumnsAdded(ColumnsAdded {
                declared: base.declared.with_columns_of(&columns_from.declared)?,
                base,
                columns_from,
            }),
        })
    }

    /// An output `declared` an image of `Radiance`, of the colour kind the
    /// generic `input` is bound to ([`KindOf`]).
    pub fn kind_of(id: SlotId, input: &InputSlotContract, declared: SimpleType) -> Self {
        Self {
            id,
            role: None,
            content: OutputContent::KindOf(KindOf {
                input: input.id.clone(),
                declared,
            }),
        }
    }

    pub fn with_role(self, role: Role) -> Self {
        Self {
            role: Some(role),
            ..self
        }
    }

    /// `None` for a Bundle, or what inputs received.
    pub fn simple(&self) -> Option<&SimpleOutput> {
        match &self.content {
            OutputContent::Simple(simple) => Some(simple),
            OutputContent::Bundle(_)
            | OutputContent::SameAs(_)
            | OutputContent::ColumnsAdded(_)
            | OutputContent::KindOf(_) => None,
        }
    }

    /// `None` for a Bundle, or what inputs received.
    pub fn simple_mut(&mut self) -> Option<&mut SimpleOutput> {
        match &mut self.content {
            OutputContent::Simple(simple) => Some(simple),
            OutputContent::Bundle(_)
            | OutputContent::SameAs(_)
            | OutputContent::ColumnsAdded(_)
            | OutputContent::KindOf(_) => None,
        }
    }

    /// Derived from its content: a Bundle's from its members, what a
    /// generic input received its declared type, until a placement binds it
    /// (`Self::bound_type`).
    pub fn slot_type(&self) -> SlotType {
        match &self.content {
            OutputContent::Simple(simple) => SlotType::Simple(simple.slot_type.clone()),
            OutputContent::Bundle(bundle) => bundle.slot_type(),
            OutputContent::SameAs(same_as) => same_as.declared.clone(),
            OutputContent::ColumnsAdded(columns_added) => columns_added.declared.clone(),
            OutputContent::KindOf(kind_of) => SlotType::Simple(kind_of.declared.clone()),
        }
    }

    /// What each of its simple parts produces, in the order and with the
    /// paths of `SlotType::leaves`: itself when simple, and each part of
    /// what generic inputs received as the input it comes from received it.
    pub fn leaf_produces(&self) -> Vec<(MemberPath, Produces)> {
        match &self.content {
            OutputContent::SameAs(same_as) => {
                return same_as_produces(&same_as.declared, &same_as.input);
            }
            OutputContent::ColumnsAdded(columns_added) => {
                return columns_added_produces(
                    &columns_added.declared,
                    &columns_added.columns_from.declared,
                    &columns_added.base.input,
                    &columns_added.columns_from.input,
                );
            }
            OutputContent::KindOf(_) => return vec![(MemberPath::root(), Produces::AtRuntime)],
            OutputContent::Simple(_) | OutputContent::Bundle(_) => {}
        }
        let mut leaves = Vec::new();
        for_each_leaf(self, &mut |ids, simple: &SimpleOutput, _| {
            leaves.push((MemberPath::from_ids(ids), simple.produces.clone()));
        });
        leaves
    }
}

/// Each part of `slot_type`, produced as the input `input` received the
/// same part: what an output the same as `input` gives.
pub fn same_as_produces(slot_type: &SlotType, input: &SlotId) -> Vec<(MemberPath, Produces)> {
    slot_type
        .leaves()
        .into_iter()
        .map(|(path, _)| (path, Produces::SameAs(input.clone())))
        .collect()
}

/// Each part of `slot_type`, the Table `base` received with the columns of
/// `added_type`, received by `columns_from`, added: produced as the input it
/// comes from received the same part - `columns_from` for a member of
/// `added_type`, `base` otherwise.
pub fn columns_added_produces(
    slot_type: &SlotType,
    added_type: &SlotType,
    base: &SlotId,
    columns_from: &SlotId,
) -> Vec<(MemberPath, Produces)> {
    let added_ids: Vec<&SlotId> = match added_type {
        SlotType::Bundle { bundle, .. } => {
            bundle.members().iter().map(|member| &member.id).collect()
        }
        SlotType::Simple(_) => Vec::new(),
    };
    slot_type
        .leaves()
        .into_iter()
        .map(|(path, _)| {
            let from = match path.split_first() {
                Some((id, _)) if added_ids.contains(&id) => columns_from,
                Some(_) | None => base,
            };
            (path, Produces::SameAs(from.clone()))
        })
        .collect()
}

impl SlotTree for OutputSlotContract {
    type Leaf = SimpleOutput;
    type Member = OutputSlotContract;
    fn split(&self) -> Split<'_, Self> {
        match &self.content {
            OutputContent::Simple(simple) => Split::Leaf(simple),
            OutputContent::Bundle(bundle) => Split::Bundle {
                members: &bundle.members,
                optional: bundle.optional,
            },
            OutputContent::SameAs(_)
            | OutputContent::ColumnsAdded(_)
            | OutputContent::KindOf(_) => Split::Unbound,
        }
    }
    fn member(member: &Self) -> (&SlotId, &Self) {
        (&member.id, member)
    }
}

impl SlotContract for OutputSlotContract {
    fn id(&self) -> &SlotId {
        &self.id
    }
    fn role(&self) -> Option<&Role> {
        self.role.as_ref()
    }
    fn slot_type(&self) -> SlotType {
        OutputSlotContract::slot_type(self)
    }
}

impl<Slot: SlotContract> BundleContract<Slot> {
    /// Errors as [`Bundle::new`] does for the members' types and roles.
    pub fn new(members: Vec<Slot>, shared_extent: bool) -> Result<Self> {
        Bundle::new(members.iter().map(member_of).collect(), shared_extent)?;
        Ok(Self {
            members,
            shared_extent,
            optional: false,
        })
    }

    pub fn optional(self) -> Self {
        Self {
            optional: true,
            ..self
        }
    }

    pub fn members(&self) -> &[Slot] {
        &self.members
    }

    pub fn slot_type(&self) -> SlotType {
        SlotType::Bundle {
            bundle: Bundle::from_verified_members(
                self.members.iter().map(member_of).collect(),
                self.shared_extent,
            ),
            optional: self.optional,
        }
    }
}

fn member_of(slot: &impl SlotContract) -> Member {
    Member {
        id: slot.id().clone(),
        slot_type: slot.slot_type(),
        role: slot.role().cloned(),
    }
}

/// The serialized form, checked by [`BundleContract::new`] when read.
#[derive(Deserialize)]
struct BundleContractParts<Slot> {
    members: Vec<Slot>,
    #[serde(default)]
    shared_extent: bool,
    #[serde(default)]
    optional: bool,
}

impl<Slot: SlotContract> TryFrom<BundleContractParts<Slot>> for BundleContract<Slot> {
    type Error = utils::Error;
    fn try_from(parts: BundleContractParts<Slot>) -> Result<Self> {
        Ok(Self {
            optional: parts.optional,
            ..BundleContract::new(parts.members, parts.shared_extent)?
        })
    }
}

impl Condition {
    /// The inputs whose values decide.
    pub fn controlling_slots(&self) -> Vec<&SlotId> {
        match self {
            Condition::IsTrue(slot) | Condition::IsOneOf { slot, .. } => vec![slot],
            Condition::AnyOf(conditions) | Condition::AllOf(conditions) => conditions
                .iter()
                .flat_map(Condition::controlling_slots)
                .collect(),
        }
    }

    /// Whether it holds, each controlling input's value read with `value_of`. An input whose
    /// value is unknown - `None`: a wire feeds it - or of another kind than its condition reads
    /// counts as holding: the input it conditions counts as used while it may be.
    pub fn holds<'a>(&self, value_of: &impl Fn(&SlotId) -> Option<&'a Value>) -> bool {
        match self {
            Condition::IsTrue(slot) => match value_of(slot) {
                Some(Value::Bool(value)) => value.0,
                _ => true,
            },
            Condition::IsOneOf { slot, options } => match value_of(slot) {
                Some(Value::Enum(value)) => value.as_str().is_none_or(|selected| {
                    options.iter().any(|option| option.as_str() == selected)
                }),
                _ => true,
            },
            Condition::AnyOf(conditions) => conditions.iter().any(|part| part.holds(value_of)),
            Condition::AllOf(conditions) => conditions.iter().all(|part| part.holds(value_of)),
        }
    }
}

impl Signature {
    pub fn new() -> Self {
        Self::default()
    }

    /// Errors on the first slot that breaks a rule a declaration must follow.
    pub fn verify(&self) -> Result<()> {
        if let Some(duplicate) = first_duplicate(self.slots().map(|(id, _)| id)) {
            return Err(
                user_error!("two slots have the id `{duplicate}`").fix("rename one of them")
            );
        }
        for input in &self.inputs {
            self.verify_input(input)
                .with_context(|| format!("in input `{}`", input.id))?;
        }
        for output in &self.outputs {
            self.verify_output(output)
                .with_context(|| format!("in output `{}`", output.id))?;
        }
        match first_duplicate(self.archetype_parts()) {
            Some(part) => Err(user_error!("two slots play {}", part.label())),
            None => Ok(()),
        }
    }

    /// The archetype the slots' parts make, if any.
    pub fn archetype(&self) -> Option<Archetype> {
        let parts: Vec<ArchetypePart> = self.archetype_parts().collect();
        Archetype::of(&parts)
    }

    /// Every slot's id and role, inputs first.
    fn slots(&self) -> impl Iterator<Item = (&SlotId, Option<&Role>)> {
        let inputs = self
            .inputs
            .iter()
            .map(|input| (&input.id, input.role.as_ref()));
        let outputs = self
            .outputs
            .iter()
            .map(|output| (&output.id, output.role.as_ref()));
        inputs.chain(outputs)
    }

    fn archetype_parts(&self) -> impl Iterator<Item = ArchetypePart> {
        self.slots().filter_map(|(_, role)| match role {
            Some(Role::Archetype(part)) => Some(*part),
            _ => None,
        })
    }

    fn input(&self, id: &SlotId) -> Option<&InputSlotContract> {
        self.inputs.iter().find(|input| &input.id == id)
    }

    /// `input`, or a member of it at any depth: a member is verified as an
    /// input of its own, the inputs it names being the signature's, but is
    /// used and compiled as its Bundle is, so it says neither.
    fn verify_input(&self, input: &InputSlotContract) -> Result<()> {
        let slot_type = input.slot_type();
        match &input.content {
            InputContent::Simple(simple) => {
                // "Any colour" accepts what it declares when bound to a
                // display colour, its light part checked on its own.
                let accepted_kind = match input.generic {
                    true => {
                        verify_any_colour(simple)?;
                        &TypeKind::Color
                    }
                    false => simple.slot_type.kind(),
                };
                self.verify_accepts(simple, accepted_kind)?;
                self.verify_same_encoding_as(simple)?;
                verify_domain(&slot_type, simple.domain.as_ref())?;
                verify_options(&slot_type, &simple.options)?;
            }
            InputContent::Bundle(bundle) => {
                // A generic input's bound may be a Table of no column, which
                // every Table is a subtype of.
                if !input.generic {
                    verify_not_empty(bundle)?;
                }
                for member in bundle.members() {
                    verify_bundle_member(member)
                        .and_then(|()| self.verify_input(member))
                        .with_context(|| format!("in member `{}`", member.id))?;
                }
            }
        }
        if let Some(role) = &input.role {
            self.verify_role(&slot_type, role, Side::Input)?;
        }
        if let Some(condition) = &input.used_when {
            self.verify_condition(input, condition)?;
        }
        Ok(())
    }

    fn verify_output(&self, output: &OutputSlotContract) -> Result<()> {
        let slot_type = output.slot_type();
        match &output.content {
            OutputContent::Simple(simple) => {
                self.verify_produces(simple)?;
                verify_domain(&slot_type, simple.domain.as_ref())?;
                verify_options(&slot_type, &simple.options)?;
            }
            OutputContent::Bundle(bundle) => {
                verify_not_empty(bundle)?;
                for member in bundle.members() {
                    if matches!(
                        member.content,
                        OutputContent::SameAs(_)
                            | OutputContent::ColumnsAdded(_)
                            | OutputContent::KindOf(_)
                    ) {
                        return Err(user_error!(
                            "the member `{}` is what an input received: only a whole output is",
                            member.id
                        ));
                    }
                    self.verify_output(member)
                        .with_context(|| format!("in member `{}`", member.id))?;
                }
            }
            OutputContent::SameAs(same_as) => self.verify_same_as(same_as)?,
            OutputContent::ColumnsAdded(columns_added) => {
                self.verify_same_as(&columns_added.base)?;
                self.verify_same_as(&columns_added.columns_from)?;
                let declared = columns_added
                    .base
                    .declared
                    .with_columns_of(&columns_added.columns_from.declared)?;
                if declared != columns_added.declared {
                    return Err(user_error!(
                        "it is declared a {}, but adds the columns of `{}` to `{}`, a {declared}",
                        columns_added.declared,
                        columns_added.columns_from.input,
                        columns_added.base.input
                    ));
                }
            }
            OutputContent::KindOf(kind_of) => self.verify_kind_of(kind_of)?,
        }
        if let Some(role) = &output.role {
            self.verify_role(&slot_type, role, Side::Output)?;
        }
        Ok(())
    }

    /// What `input` accepts holds `kind`, its kind (or the display colour
    /// "any colour" may be bound to), accepts something, reads only inputs
    /// that exist, and stores an alpha exactly for a type with one.
    fn verify_accepts(&self, input: &SimpleInput, kind: &TypeKind) -> Result<()> {
        let colors = match &input.accepts {
            Accepts::List(list) => {
                verify_encodings(kind, list)?;
                verify_unsigned(list, input.domain.as_ref())?;
                return verify_alpha(&input.slot_type, list.iter().filter_map(Encoding::alpha));
            }
            Accepts::Color(colors) => colors,
        };
        if !kind.is_color() {
            return Err(user_error!("a {kind:?} accepts no colour parts"));
        }
        if colors.color.is_none() && colors.radiance.is_none() {
            return Err(user_error!("it accepts colours of neither kind"));
        }
        self.verify_reads_inputs(colors.slots_named())?;
        let alphas = colors.listed_alphas();
        verify_alpha(&input.slot_type, alphas.iter().copied())?;
        // Alphas another input names are known only at runtime.
        if colors.alpha_removal == AlphaRemoval::Drop
            && !alphas.is_empty()
            && !alphas.contains(&AlphaEncoding::Opaque)
        {
            return Err(user_error!(
                "it drops the alpha of what it reads, but accepts no colour without alpha"
            ));
        }
        match input.accepts.listed(kind) {
            Some(listed) if listed.is_empty() => Err(user_error!(
                "none of the colour encodings it lists can hold a {kind:?}"
            )
            .fix("list a float width, or sRGB in 8 bits")),
            Some(_) | None => Ok(()),
        }
    }

    /// What `same_as` gives is a generic input's, as that input declares it.
    fn verify_same_as(&self, same_as: &SameAsInput) -> Result<()> {
        let Some(input) = self.input(&same_as.input) else {
            return Err(user_error!(
                "it gives what `{}` received, which is not an input",
                same_as.input
            ));
        };
        if !input.generic {
            return Err(user_error!(
                "it gives what `{}` received, which is not generic",
                same_as.input
            )
            .fix("make the input generic, or declare the output's type"));
        }
        if input.slot_type() != same_as.declared {
            return Err(user_error!(
                "it is declared a {}, but gives what `{}` received, declared a {}",
                same_as.declared,
                same_as.input,
                input.slot_type()
            ));
        }
        Ok(())
    }

    /// What `kind_of` gives is an image of `Radiance` until bound, of the
    /// kind of a generic input of one colour.
    fn verify_kind_of(&self, kind_of: &KindOf) -> Result<()> {
        if *kind_of.declared.kind() != TypeKind::Radiance
            || kind_of.declared.shape() != Shape::Image
        {
            return Err(user_error!(
                "it is of the colour kind of `{}`, but declared a {}",
                kind_of.input,
                SlotType::Simple(kind_of.declared.clone())
            )
            .fix("declare it an image of `Radiance`"));
        }
        match self.input(&kind_of.input) {
            Some(input) if input.generic && input.simple().is_some() => Ok(()),
            Some(_) | None => Err(user_error!(
                "it is of the colour kind of `{}`, which is no generic colour input",
                kind_of.input
            )),
        }
    }

    /// The input `input` shares its encoding with exists, and is of its kind.
    fn verify_same_encoding_as(&self, input: &SimpleInput) -> Result<()> {
        let Some(shared) = &input.same_encoding_as else {
            return Ok(());
        };
        let kind = input.slot_type.kind();
        match self.input(shared).and_then(InputSlotContract::simple) {
            Some(other) if other.slot_type.kind() == kind => Ok(()),
            Some(_) => Err(user_error!(
                "it shares its encoding with `{shared}`, of another kind"
            )),
            None => Err(user_error!(
                "it shares its encoding with `{shared}`, which is not a simple input"
            )),
        }
    }

    /// What `output` produces holds its kind, reads only inputs that exist,
    /// and stores an alpha exactly for a type with one.
    fn verify_produces(&self, output: &SimpleOutput) -> Result<()> {
        let kind = output.slot_type.kind();
        match &output.produces {
            Produces::Fixed(encoding) => {
                let encodings = std::slice::from_ref(encoding);
                verify_encodings(kind, encodings)?;
                verify_unsigned(encodings, output.domain.as_ref())?;
                verify_alpha(&output.slot_type, encoding.alpha())
            }
            Produces::SameAs(slot) | Produces::NamedBy(slot) => self.verify_reads_inputs([slot]),
            Produces::AtRuntime => Ok(()),
            Produces::Join(joined) => {
                if !matches!(kind, TypeKind::Color) {
                    return Err(user_error!(
                        "a {kind:?} joins no encodings: only `Color`s join"
                    ));
                }
                if joined.is_empty() {
                    return Err(user_error!("it joins the encodings of no input"));
                }
                self.verify_reads_inputs(joined)?;
                self.verify_joined_inputs(joined)
            }
            Produces::Color(ColorProduces {
                space,
                alpha,
                storage,
            }) => {
                if !kind.is_color() {
                    return Err(user_error!("a {kind:?} produces no colour parts"));
                }
                if let Produced::Fixed(alpha) = alpha {
                    verify_alpha(&output.slot_type, Some(*alpha))?;
                }
                self.verify_reads_inputs(
                    [
                        produced_slot(space),
                        produced_slot(alpha),
                        produced_slot(storage),
                    ]
                    .into_iter()
                    .flatten(),
                )
            }
        }
    }

    /// Each of `joined` is a `Color` input accepting one space and one alpha,
    /// the same for all of them: `Encoding::join` keeps the first's.
    fn verify_joined_inputs(&self, joined: &[SlotId]) -> Result<()> {
        let mut agreed = None;
        for slot in joined {
            let Some(input) = self
                .input(slot)
                .and_then(InputSlotContract::simple)
                .filter(|input| *input.slot_type.kind() == TypeKind::Color)
            else {
                return Err(user_error!(
                    "it joins the encoding of `{slot}`, which holds no `Color`"
                ));
            };
            let listed = input.accepts.listed(&TypeKind::Color).unwrap_or_default();
            let mut pairs = Vec::new();
            for encoding in &listed {
                let pair = (encoding.color_space(), encoding.alpha());
                if !pairs.contains(&pair) {
                    pairs.push(pair);
                }
            }
            let [pair] = pairs[..] else {
                return Err(user_error!(
                    "it joins the encoding of `{slot}`, which accepts {} colour spaces and alphas: a join needs one",
                    pairs.len()
                ));
            };
            match agreed {
                Some(agreed) if agreed != pair => {
                    return Err(user_error!(
                        "it joins inputs accepting different colour spaces or alphas: `{slot}` disagrees with the first"
                    ));
                }
                Some(_) => {}
                None => agreed = Some(pair),
            }
        }
        Ok(())
    }

    /// Every slot an encoding is read from is an input.
    fn verify_reads_inputs<'a>(&self, slots: impl IntoIterator<Item = &'a SlotId>) -> Result<()> {
        match slots.into_iter().find(|slot| self.input(slot).is_none()) {
            Some(slot) => Err(user_error!(
                "its encoding comes from `{slot}`, which is not an input"
            )),
            None => Ok(()),
        }
    }

    fn verify_role(&self, slot_type: &SlotType, role: &Role, side: Side) -> Result<()> {
        if !role.accepts(slot_type) {
            return Err(user_error!(
                "a {slot_type:?} slot cannot play the {role} role"
            ));
        }
        if let Some(expected) = role.side()
            && expected != side
        {
            return Err(user_error!(
                "the {role} role is played by an {expected:?}, not an {side:?}"
            ));
        }
        if let Role::Inherited(InheritedRole::RenderSize { for_outputs }) = role {
            let image_outputs: Vec<&SlotId> = self
                .outputs
                .iter()
                .filter(|output| {
                    output
                        .simple()
                        .is_some_and(|simple| simple.slot_type.shape() == Shape::Image)
                })
                .map(|output| &output.id)
                .collect();
            if for_outputs.is_empty() && image_outputs.len() != 1 {
                return Err(user_error!(
                    "its render size names no output, but the scene has {} image outputs",
                    image_outputs.len()
                )
                .fix("name the outputs it is for"));
            }
            if let Some(other) = for_outputs
                .iter()
                .find(|output| !image_outputs.contains(output))
            {
                return Err(user_error!(
                    "its render size is for `{other}`, which is not an image output"
                ));
            }
        }
        Ok(())
    }

    fn verify_condition(&self, input: &InputSlotContract, condition: &Condition) -> Result<()> {
        if let Some(through) = self.controls_itself(input) {
            return Err(user_error!(
                "whether it is used depends, through `{through}`, on itself"
            ));
        }
        self.verify_condition_part(condition)
    }

    fn verify_condition_part(&self, condition: &Condition) -> Result<()> {
        let (controlling, options) = match condition {
            Condition::IsTrue(slot) => (slot, None),
            Condition::IsOneOf { slot, options } => (slot, Some(options)),
            Condition::AnyOf(conditions) | Condition::AllOf(conditions) => {
                if conditions.is_empty() {
                    return Err(user_error!("its `AnyOf` or `AllOf` lists no condition")
                        .fix("list at least one condition, or remove `used_when`"));
                }
                return conditions
                    .iter()
                    .try_for_each(|condition| self.verify_condition_part(condition));
            }
        };
        let Some(target) = self.input(controlling) else {
            return Err(user_error!(
                "it is used depending on `{controlling}`, which is not an input"
            ));
        };
        let target_kind = target.slot_type().single_kind().copied();
        match (target_kind, options) {
            (Some(TypeKind::Bool), None) => Ok(()),
            (Some(TypeKind::Enum), Some(options)) => {
                let declared = target
                    .simple()
                    .map(|simple| simple.options.as_slice())
                    .unwrap_or_default();
                if options.is_empty() {
                    return Err(user_error!(
                        "it is used for none of `{controlling}`'s options"
                    ));
                }
                match options.iter().find(|option| !declared.contains(option)) {
                    Some(unknown) => Err(user_error!("`{controlling}` has no option `{unknown}`")),
                    None => Ok(()),
                }
            }
            _ => Err(user_error!(
                "it is used depending on `{controlling}`, which is neither a Bool nor an Enum"
            )),
        }
    }

    /// The input through which following `used_when` from `input` leads back to it, if it does.
    fn controls_itself<'a>(&'a self, input: &'a InputSlotContract) -> Option<&'a SlotId> {
        let mut visited = HashSet::new();
        let mut to_visit: Vec<&InputSlotContract> = vec![input];
        while let Some(current) = to_visit.pop() {
            let Some(condition) = &current.used_when else {
                continue;
            };
            for controlling in condition.controlling_slots() {
                if controlling == &input.id {
                    return Some(&current.id);
                }
                if visited.insert(controlling) {
                    to_visit.extend(self.input(controlling));
                }
            }
        }
        None
    }
}

/// A Bundle of no member, the bound of a generic input, is a type nothing
/// else declares.
fn verify_not_empty<Slot>(bundle: &BundleContract<Slot>) -> Result<()> {
    match bundle.members.is_empty() {
        true => Err(user_error!("it is a Bundle of no member")
            .fix("declare its members, or make it a generic input")),
        false => Ok(()),
    }
}

/// A simple generic input is "any colour", bound to a `Color` or to
/// `Radiance`: declared `Radiance`, the widest colour kind, as one value or
/// an image, accepting colours part by part, of either kind.
fn verify_any_colour(input: &SimpleInput) -> Result<()> {
    if *input.slot_type.kind() != TypeKind::Radiance
        || !matches!(input.slot_type.shape(), Shape::Single | Shape::Image)
    {
        return Err(user_error!(
            "a generic input is a Bundle, or any colour, but it is declared a {}",
            SlotType::Simple(input.slot_type.clone())
        )
        .fix("declare it `Radiance`, single or an image, or make it a Bundle"));
    }
    let Accepts::Color(colors) = &input.accepts else {
        return Err(user_error!(
            "a generic colour input accepts colours part by part, to be bound to either kind"
        ));
    };
    match Accepts::Color(colors.clone()).listed(&TypeKind::Radiance) {
        Some(listed) if listed.is_empty() => Err(user_error!(
            "a generic colour input accepts no `Radiance`, which it may be bound to"
        )
        .fix("list the `Radiance` it accepts")),
        Some(_) | None => Ok(()),
    }
}

/// A member is received with its Bundle, whole: whether it is used, and
/// whether it shapes the code, are the Bundle's.
fn verify_bundle_member(member: &InputSlotContract) -> Result<()> {
    if member.generic {
        return Err(user_error!("a Bundle member is received with its Bundle")
            .fix("make the whole input generic"));
    }
    if member.used_when.is_some() {
        return Err(
            user_error!("a Bundle member is used whenever its Bundle is")
                .fix("put the condition on the Bundle"),
        );
    }
    if member.compile_time {
        return Err(user_error!("a Bundle member is compiled as its Bundle is")
            .fix("mark the Bundle as compile-time"));
    }
    Ok(())
}

fn verify_encodings(kind: &TypeKind, declared: &[Encoding]) -> Result<()> {
    if declared.is_empty() {
        return Err(user_error!("it lists no encoding").fix("list the encodings it accepts"));
    }
    match declared.iter().find(|encoding| !encoding.stores(kind)) {
        Some(foreign) => Err(user_error!("{foreign:?} does not store a {kind:?}")),
        None => Ok(()),
    }
}

/// An encoding holds exactly its type's values: a colour with alpha stores
/// it, straight or premultiplied, and one without stores none (`Opaque`).
fn verify_alpha(
    slot_type: &SimpleType,
    alphas: impl IntoIterator<Item = AlphaEncoding>,
) -> Result<()> {
    let has_alpha = slot_type.wrappers().with_alpha;
    match alphas
        .into_iter()
        .find(|alpha| alpha.has_alpha() != has_alpha)
    {
        Some(alpha) if has_alpha => Err(user_error!(
            "a colour with alpha is stored {alpha:?}, which drops its alpha"
        )),
        Some(alpha) => Err(user_error!(
            "a colour without alpha is stored {alpha:?}, as if it had one"
        )
        .fix("store it Opaque")),
        None => Ok(()),
    }
}

fn produced_slot<T>(produced: &Produced<T>) -> Option<&SlotId> {
    match produced {
        Produced::SameAs(slot) | Produced::NamedBy(slot) => Some(slot),
        Produced::Fixed(_) | Produced::AtRuntime => None,
    }
}

fn verify_options(slot_type: &SlotType, options: &[OptionId]) -> Result<()> {
    let is_enum = slot_type
        .as_simple()
        .is_some_and(|simple| *simple.kind() == TypeKind::Enum);
    match (is_enum, options.is_empty()) {
        (true, true) => Err(user_error!("an Enum has no option").fix("list its options")),
        (false, false) => Err(user_error!(
            "a {slot_type:?} has no options: only an Enum has"
        )),
        (true, false) => match first_duplicate(options) {
            Some(duplicate) => Err(user_error!("it has the option `{duplicate}` twice")),
            None => Ok(()),
        },
        (false, true) => Ok(()),
    }
}

/// An unsigned width holds only a slot that never receives a negative value.
fn verify_unsigned(declared: &[Encoding], domain: Option<&Domain>) -> Result<()> {
    if !declared.iter().any(Encoding::is_unsigned) {
        return Ok(());
    }
    match domain {
        Some(domain) if Domain::NON_NEGATIVE.contains(domain) => Ok(()),
        _ => Err(
            user_error!("an unsigned encoding needs a domain at or above 0")
                .fix("declare its domain, or a signed width"),
        ),
    }
}

fn verify_domain(slot_type: &SlotType, domain: Option<&Domain>) -> Result<()> {
    let Some(domain) = domain else {
        return Ok(());
    };
    let of_kind = slot_type
        .as_simple()
        .and_then(|simple| Domain::of_kind(simple.kind()));
    let Some(of_kind) = of_kind else {
        return Err(user_error!("a {slot_type:?} has no domain"));
    };
    if !of_kind.contains(domain) {
        return Err(user_error!(
            "its domain reaches outside what a {slot_type:?} holds"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::val_bool::BoolValue;
    use crate::val_enum::EnumValue;
    use crate::{
        AcceptedRange, BoolWidth, ClockRole, ColorAccepts, ColorParts, ColorSpace, ColorStorage,
        ElementRole, FloatWidth, IntWidth, NormalizedWidth, Part, RadianceToColor,
        RadianceUnit,
    };

    fn id(text: &str) -> SlotId {
        SlotId::new(text).unwrap()
    }

    fn number(name: &str) -> InputSlotContract {
        InputSlotContract::new(
            id(name),
            SimpleType::single(TypeKind::Number),
            Accepts::List(vec![Encoding::Number(FloatWidth::F32)]),
        )
    }

    fn toggle(name: &str) -> InputSlotContract {
        InputSlotContract::new(
            id(name),
            SimpleType::single(TypeKind::Bool),
            Accepts::List(vec![Encoding::Bool(BoolWidth::Native)]),
        )
    }

    fn enumeration(name: &str, options: Vec<OptionId>) -> InputSlotContract {
        let mut mode = InputSlotContract::new(
            id(name),
            SimpleType::single(TypeKind::Enum),
            Accepts::List(vec![Encoding::Enum]),
        );
        if let Some(simple) = mode.simple_mut() {
            simple.options = options;
        }
        mode
    }

    /// `input`, its simple part changed by `change`.
    fn with_simple(
        mut input: InputSlotContract,
        change: impl FnOnce(&mut SimpleInput),
    ) -> InputSlotContract {
        if let Some(simple) = input.simple_mut() {
            change(simple);
        }
        input
    }

    fn used_when(input: InputSlotContract, controlling: &str) -> InputSlotContract {
        InputSlotContract {
            used_when: Some(Condition::IsTrue(id(controlling))),
            ..input
        }
    }

    fn image_output(name: &str) -> OutputSlotContract {
        let encoding = Encoding::SRGB_U8_STRAIGHT;
        OutputSlotContract::new(id(name), SimpleType::COLOR_IMAGE, Produces::Fixed(encoding))
    }

    fn signature(inputs: Vec<InputSlotContract>) -> Signature {
        Signature {
            inputs,
            outputs: vec![image_output("image")],
        }
    }

    /// An output joins the encodings of `Color` inputs only, at least one,
    /// and is a `Color` itself.
    #[test]
    fn a_join_reads_colour_inputs_into_a_colour() {
        let image = |name: &str| {
            InputSlotContract::new(
                id(name),
                SimpleType::COLOR_IMAGE,
                Accepts::only(Encoding::SRGB_U8_STRAIGHT),
            )
        };
        let joining = |slot_type: SimpleType, joined: &[&str], inputs| Signature {
            inputs,
            outputs: vec![OutputSlotContract::new(
                id("output"),
                slot_type,
                Produces::Join(joined.iter().map(|name| id(name)).collect()),
            )],
        };
        let images = || vec![image("image"), image("mask"), number("amount")];
        let join = |joined: &[&str]| joining(SimpleType::COLOR_IMAGE, joined, images());
        assert!(join(&["image", "mask"]).verify().is_ok());
        assert!(join(&[]).verify().is_err());
        assert!(join(&["image", "missing"]).verify().is_err());
        assert!(join(&["image", "amount"]).verify().is_err());
        let numbers = SimpleType::single(TypeKind::Number);
        assert!(joining(numbers, &["image"], images()).verify().is_err());
        let radiance = InputSlotContract::new(
            id("light"),
            SimpleType::RADIANCE_IMAGE,
            Accepts::only(Encoding::radiance(
                FloatWidth::F16,
                RadianceUnit::Relative,
                AlphaEncoding::Premultiplied,
            )),
        );
        let with_radiance = vec![image("image"), radiance];
        assert!(
            joining(SimpleType::COLOR_IMAGE, &["image", "light"], with_radiance)
                .verify()
                .is_err(),
            "a `Radiance` input joins nothing"
        );
        let premultiplied = InputSlotContract::new(
            id("mask"),
            SimpleType::COLOR_IMAGE,
            Accepts::only(Encoding::SRGB_U8_PREMULTIPLIED),
        );
        let disagreeing = vec![image("image"), premultiplied];
        assert!(
            joining(SimpleType::COLOR_IMAGE, &["image", "mask"], disagreeing)
                .verify()
                .is_err(),
            "inputs accepting different alphas"
        );
        let either_alpha = InputSlotContract::new(
            id("mask"),
            SimpleType::COLOR_IMAGE,
            Accepts::List(vec![
                Encoding::SRGB_U8_STRAIGHT,
                Encoding::SRGB_U8_PREMULTIPLIED,
            ]),
        );
        assert!(
            joining(
                SimpleType::COLOR_IMAGE,
                &["mask"],
                vec![either_alpha]
            )
            .verify()
            .is_err(),
            "an input accepting two alphas"
        );
    }

    #[test]
    fn a_well_formed_signature_verifies() {
        let gated = used_when(number("glow_radius"), "glow");
        assert!(signature(vec![toggle("glow"), gated]).verify().is_ok());
    }

    #[test]
    fn two_slots_cannot_share_an_id_even_on_both_sides() {
        assert!(
            signature(vec![number("radius"), number("radius")])
                .verify()
                .is_err()
        );
        assert!(signature(vec![number("image")]).verify().is_err());
    }

    #[test]
    fn an_encoding_must_store_its_slots_kind() {
        let wrong = with_simple(number("radius"), |simple| {
            simple.accepts = Accepts::List(vec![Encoding::Bool(BoolWidth::Native)]);
        });
        assert!(signature(vec![wrong]).verify().is_err());
    }

    #[test]
    fn an_input_accepts_at_least_one_encoding() {
        let wrong = with_simple(number("radius"), |simple| {
            simple.accepts = Accepts::List(vec![])
        });
        assert!(signature(vec![wrong]).verify().is_err());
    }

    fn tint(slot_type: SimpleType, alpha: AlphaEncoding) -> InputSlotContract {
        InputSlotContract::new(
            id("tint"),
            slot_type,
            Accepts::only(Encoding::Color {
                storage: ColorStorage::U8,
                space: ColorSpace::Srgb,
                alpha,
            }),
        )
    }

    /// A colour without alpha has nothing to premultiply by.
    #[test]
    fn a_colour_without_alpha_is_never_premultiplied() {
        let without_alpha = SimpleType::single(TypeKind::Color);
        let premultiplied = tint(without_alpha.clone(), AlphaEncoding::Premultiplied);
        assert!(signature(vec![premultiplied]).verify().is_err());
        let opaque = tint(without_alpha, AlphaEncoding::Opaque);
        assert!(signature(vec![opaque]).verify().is_ok());
    }

    /// An encoding without alpha would lose a colour's.
    #[test]
    fn a_colour_with_alpha_is_never_stored_opaque() {
        let with_alpha = SimpleType::single(TypeKind::Color).with_alpha();
        let opaque = tint(with_alpha.clone(), AlphaEncoding::Opaque);
        assert!(signature(vec![opaque]).verify().is_err());
        let premultiplied = tint(with_alpha, AlphaEncoding::Premultiplied);
        assert!(signature(vec![premultiplied]).verify().is_ok());
    }

    /// Dropping alpha is a way to read a colour without one: a reader
    /// accepting none has no alpha to drop.
    #[test]
    fn only_a_reader_of_colours_without_alpha_drops_alpha() {
        let dropping = |slot_type, alpha| {
            InputSlotContract::new(
                id("tint"),
                slot_type,
                Accepts::Color(ColorAccepts {
                    color: Some(ColorParts {
                        spaces: Part::List(vec![ColorSpace::LinearSrgb]),
                        alphas: Part::List(vec![alpha]),
                        widths: Part::List(vec![NormalizedWidth::F16]),
                        range: AcceptedRange::Overshoot,
                    }),
                    radiance: None,
                    alpha_removal: AlphaRemoval::Drop,
                    radiance_to_color: RadianceToColor::default(),
                }),
            )
        };
        let image = SimpleType::image(TypeKind::Color);
        let without_alpha = dropping(image.clone(), AlphaEncoding::Opaque);
        assert!(signature(vec![without_alpha]).verify().is_ok());
        let with_alpha = dropping(image.with_alpha(), AlphaEncoding::Straight);
        assert!(signature(vec![with_alpha]).verify().is_err());
    }

    #[test]
    fn a_condition_must_name_a_bool_or_enum_input() {
        let on_number = used_when(number("strength"), "radius");
        assert!(
            signature(vec![number("radius"), on_number])
                .verify()
                .is_err()
        );
        let on_nothing = used_when(number("strength"), "missing");
        assert!(signature(vec![on_nothing]).verify().is_err());
    }

    #[test]
    fn conditions_cannot_loop() {
        assert!(
            signature(vec![used_when(toggle("glow"), "glow")])
                .verify()
                .is_err()
        );
        let first = used_when(toggle("first"), "second");
        let second = used_when(toggle("second"), "first");
        assert!(signature(vec![first, second]).verify().is_err());
    }

    #[test]
    fn any_of_verifies_each_condition_and_finds_a_loop_through_any() {
        let any_of = |slots: &[&str]| {
            Some(Condition::AnyOf(
                slots
                    .iter()
                    .map(|slot| Condition::IsTrue(id(slot)))
                    .collect(),
            ))
        };
        let strength = InputSlotContract {
            used_when: any_of(&["drive_color", "drive_opacity"]),
            ..number("strength")
        };
        let toggles = || vec![toggle("drive_color"), toggle("drive_opacity")];
        assert!(
            signature([toggles(), vec![strength.clone()]].concat())
                .verify()
                .is_ok()
        );

        let on_missing = InputSlotContract {
            used_when: any_of(&["drive_color", "missing"]),
            ..number("strength")
        };
        assert!(
            signature([toggles(), vec![on_missing]].concat())
                .verify()
                .is_err()
        );
        let on_nothing = InputSlotContract {
            used_when: any_of(&[]),
            ..number("strength")
        };
        assert!(signature(vec![on_nothing]).verify().is_err());

        let looping = InputSlotContract {
            used_when: any_of(&["drive_color", "glow"]),
            ..toggle("glow")
        };
        assert!(
            signature(vec![toggle("drive_color"), looping])
                .verify()
                .is_err()
        );
    }

    #[test]
    fn a_condition_on_an_enum_names_its_options() {
        let fast = || OptionId::new("fast").unwrap();
        let mode = enumeration("mode", vec![fast()]);
        let on = |options: Vec<OptionId>| InputSlotContract {
            used_when: Some(Condition::IsOneOf {
                slot: id("mode"),
                options,
            }),
            ..number("speed")
        };
        let slow = OptionId::new("slow").unwrap();
        assert!(
            signature(vec![mode.clone(), on(vec![fast()])])
                .verify()
                .is_ok()
        );
        assert!(
            signature(vec![mode.clone(), on(vec![slow])])
                .verify()
                .is_err()
        );
        assert!(signature(vec![mode, on(vec![])]).verify().is_err());
    }

    #[test]
    fn all_of_verifies_each_condition_and_lists_one_at_least() {
        let all_of = |slots: &[&str]| InputSlotContract {
            used_when: Some(Condition::AllOf(
                slots
                    .iter()
                    .map(|slot| Condition::IsTrue(id(slot)))
                    .collect(),
            )),
            ..number("strength")
        };
        let toggles = || vec![toggle("glow"), toggle("drive_color")];
        let both = all_of(&["glow", "drive_color"]);
        assert!(signature([toggles(), vec![both]].concat()).verify().is_ok());
        let on_missing = all_of(&["glow", "missing"]);
        assert!(
            signature([toggles(), vec![on_missing]].concat())
                .verify()
                .is_err()
        );
        assert!(
            signature([toggles(), vec![all_of(&[])]].concat())
                .verify()
                .is_err()
        );
    }

    #[test]
    fn a_condition_holds_by_its_controlling_values_and_an_unknown_one_holds() {
        let on = Value::Bool(BoolValue(true));
        let off = Value::Bool(BoolValue(false));
        let glow = Condition::IsTrue(id("glow"));
        let color = Condition::IsTrue(id("drive_color"));
        let holds = |condition: &Condition, glow: Option<&Value>, color: Option<&Value>| {
            condition.holds(&|slot: &SlotId| match slot.as_str() {
                "glow" => glow,
                _ => color,
            })
        };
        let both = Condition::AllOf(vec![glow.clone(), color.clone()]);
        let either = Condition::AnyOf(vec![glow.clone(), color.clone()]);
        assert!(holds(&both, Some(&on), Some(&on)));
        assert!(!holds(&both, Some(&on), Some(&off)));
        assert!(holds(&either, Some(&off), Some(&on)));
        assert!(!holds(&either, Some(&off), Some(&off)));
        assert!(holds(&glow, None, Some(&off)), "a wired toggle may be on");
    }

    #[test]
    fn a_condition_on_an_enum_holds_for_its_options() {
        let fast = Condition::IsOneOf {
            slot: id("mode"),
            options: vec![OptionId::new("fast").unwrap()],
        };
        let selected = |label: &str| Value::Enum(EnumValue::label_only(label));
        let (fast_value, slow_value) = (selected("fast"), selected("slow"));
        assert!(fast.holds(&|_| Some(&fast_value)));
        assert!(!fast.holds(&|_| Some(&slow_value)));
    }

    #[test]
    fn only_an_enum_has_options_and_it_has_distinct_ones() {
        let fast = || OptionId::new("fast").unwrap();
        let mode = |options| enumeration("mode", options);
        assert!(signature(vec![mode(vec![fast()])]).verify().is_ok());
        assert!(signature(vec![mode(vec![])]).verify().is_err());
        assert!(
            signature(vec![mode(vec![fast(), fast()])])
                .verify()
                .is_err()
        );
        let number_with_options =
            with_simple(number("speed"), |simple| simple.options = vec![fast()]);
        assert!(signature(vec![number_with_options]).verify().is_err());
    }

    /// Being unsigned is a domain: a `u32` holds only a non-negative slot.
    #[test]
    fn an_unsigned_encoding_needs_a_non_negative_domain() {
        let count = |domain| {
            let count = InputSlotContract::new(
                id("count"),
                SimpleType::single(TypeKind::Integer),
                Accepts::List(vec![Encoding::Integer(IntWidth::U32)]),
            );
            with_simple(count, |simple| simple.domain = domain)
        };
        let natural = Domain::NON_NEGATIVE;
        assert!(signature(vec![count(Some(natural))]).verify().is_ok());
        assert!(signature(vec![count(None)]).verify().is_err());
        let any_sign = Domain::inclusive(-1.0, 1.0).unwrap();
        assert!(signature(vec![count(Some(any_sign))]).verify().is_err());
    }

    #[test]
    fn a_role_must_accept_its_slots_type_and_side() {
        let time = number("time").with_role(Role::Inherited(InheritedRole::Clock(
            ClockRole::CurrentTime,
        )));
        assert!(signature(vec![time]).verify().is_err());
        let finished = InputSlotContract::new(
            id("done"),
            SimpleType::single(TypeKind::Event),
            Accepts::List(vec![Encoding::Event(BoolWidth::Native)]),
        );
        assert!(
            signature(vec![finished.with_role(Role::Finished)])
                .verify()
                .is_err()
        );
    }

    #[test]
    fn a_domain_belongs_to_a_numeric_kind_and_inside_its_restriction() {
        let unit = Domain::inclusive(0.0, 1.0).unwrap();
        let on_toggle = with_simple(toggle("glow"), |simple| simple.domain = Some(unit));
        assert!(signature(vec![on_toggle]).verify().is_err());
        let normalized = InputSlotContract::new(
            id("amount"),
            SimpleType::single(TypeKind::Normalized),
            Accepts::List(vec![Encoding::Normalized(NormalizedWidth::F32)]),
        );
        let too_wide = with_simple(normalized, |simple| {
            simple.domain = Some(Domain::inclusive(0.0, 2.0).unwrap());
        });
        assert!(signature(vec![too_wide]).verify().is_err());
    }

    #[test]
    fn an_archetype_part_is_played_once_and_on_its_side() {
        let from = || number("from").with_role(Role::Archetype(ArchetypePart::TransitionFrom));
        let twice = InputSlotContract {
            id: id("again"),
            ..from()
        };
        assert!(signature(vec![from(), twice]).verify().is_err());
        let misplaced =
            image_output("image").with_role(Role::Archetype(ArchetypePart::TransitionFrom));
        let on_an_output = Signature {
            inputs: vec![],
            outputs: vec![misplaced],
        };
        assert!(on_an_output.verify().is_err());
    }

    #[test]
    fn a_render_size_names_image_outputs_or_the_only_one() {
        let size = |outputs: Vec<SlotId>| {
            InputSlotContract::new(
                id("size"),
                SimpleType::single(TypeKind::ImageSize),
                Accepts::List(vec![Encoding::ImageSize(IntWidth::I32)]),
            )
            .with_role(Role::Inherited(InheritedRole::RenderSize {
                for_outputs: outputs,
            }))
        };
        assert!(signature(vec![size(vec![id("image")])]).verify().is_ok());
        assert!(signature(vec![size(vec![])]).verify().is_ok());
        assert!(signature(vec![size(vec![id("depth")])]).verify().is_err());
        let two_images = Signature {
            inputs: vec![size(vec![])],
            outputs: vec![image_output("left"), image_output("right")],
        };
        assert!(two_images.verify().is_err());
    }

    #[test]
    fn the_archetype_comes_from_the_parts() {
        let part = |name: &str, part| number(name).with_role(Role::Archetype(part));
        let output =
            image_output("image").with_role(Role::Archetype(ArchetypePart::TransitionOutput));
        let transition = Signature {
            inputs: vec![
                part("from", ArchetypePart::TransitionFrom),
                part("to", ArchetypePart::TransitionTo),
                part("progress", ArchetypePart::TransitionProgress),
            ],
            outputs: vec![output],
        };
        assert_eq!(transition.archetype(), Some(Archetype::Transition));
        assert_eq!(signature(vec![]).archetype(), None);
    }

    /// A Bundle's members are verified as inputs of their own, and its type
    /// is derived from them, roles included.
    #[test]
    fn a_bundle_input_is_its_members() {
        let position = number("x").with_role(Role::Element(ElementRole::Position));
        let bundle = BundleContract::new(vec![position, number("y")], false).unwrap();
        let point = InputSlotContract::bundle(id("point"), bundle);
        let SlotType::Bundle {
            bundle: derived, ..
        } = point.slot_type()
        else {
            panic!("a Bundle input has a Bundle type");
        };
        assert_eq!(derived.members().len(), 2);
        assert_eq!(
            derived.members()[0].role,
            Some(Role::Element(ElementRole::Position))
        );
        assert!(signature(vec![point]).verify().is_ok());

        let wrong_member =
            with_simple(number("x"), |simple| simple.accepts = Accepts::List(vec![]));
        let wrong = BundleContract::new(vec![wrong_member], false).unwrap();
        assert!(
            signature(vec![InputSlotContract::bundle(id("point"), wrong)])
                .verify()
                .is_err()
        );
    }

    #[test]
    fn a_bundle_refuses_members_sharing_an_id() {
        assert!(BundleContract::new(vec![number("x"), number("x")], false).is_err());
        assert!(BundleContract::<InputSlotContract>::new(vec![], false).is_err());
    }

    /// A member arrives with its Bundle: a condition or a compile-time flag
    /// of its own would mean nothing.
    #[test]
    fn a_bundle_member_has_no_condition_and_is_not_compile_time() {
        let in_point = |member: InputSlotContract| {
            let bundle = BundleContract::new(vec![member], false).unwrap();
            signature(vec![
                toggle("glow"),
                InputSlotContract::bundle(id("point"), bundle),
            ])
        };
        assert!(in_point(number("x")).verify().is_ok());
        assert!(in_point(used_when(number("x"), "glow")).verify().is_err());
        let compile_time = InputSlotContract {
            compile_time: true,
            ..number("x")
        };
        assert!(in_point(compile_time).verify().is_err());
    }
}
