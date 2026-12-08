use crate::slot_type::{SlotTree, Split, for_each_leaf};
use crate::value::Value;
use crate::{
    AcceptedEncodings, AlphaEncoding, Archetype, ArchetypePart, Bundle, ByDimension, CodeEncoding,
    Dimension, Domain, ValueType,
    FunctionSignature, Generic, Genericity, Held, LeafType, Member, MemberPath, NamedTable,
    OptionId, ProducedEncoding, Role, SlotId, SlotType, StorageRequirement, Stored,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use utils::Result;

mod verify;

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
    /// How it is bound, at each placement, to the type of what is wired into it rather than read
    /// as its declared type: a Bundle to a subtype of it ([`Genericity::Subtype`]), whose declared
    /// members still accept what they list and the others take what arrives; a slot naming a
    /// generic parameter to the type the parameter is bound to ([`Genericity::Parameter`]). See
    /// [`BoundTypes`](crate::BoundTypes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generic: Option<Genericity>,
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

/// What an input receives: values of a leaf type, or a Bundle whose members are inputs of their
/// own.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum InputContent {
    /// One leaf, or one per dimension for a type naming a ValueType without its dimension (a
    /// Brick's `Position`), of which a placement reads the one of the dimension it binds
    /// (`BoundTypes::dimension`, [`InputSlotContract::leaf_in`]). A value set on one following the
    /// dimension is held in its 3D form, which a flip of dimension loses nothing of
    /// (`Value::as_family_member`).
    Leaf(Box<ByDimension<LeafInput>>),
    Bundle(BundleContract<InputSlotContract>),
    /// A scene, called as a function of this signature: no data on a wire, but code compiled
    /// into the scene calling it.
    Function(Arc<FunctionSignature>),
}

#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct LeafInput {
    pub slot_type: LeafType,
    /// Best first.
    pub encodings: AcceptedEncodings,
    /// What it needs where it reads stored data, not a value nor a function it composes: the
    /// formats it reads it in, and where a function baked for it takes its resolution.
    pub storage: Option<StorageRequirement>,
    /// The input whose encoding this one shares, the earliest in their
    /// lists (a blend's two layers): the compiler converts an image arriving
    /// here to what that one receives, which must be known when compiling.
    pub same_encoding_as: Option<SlotId>,
    /// Values outside it are never received.
    pub domain: Option<Domain>,
    /// An Enum's options, which are the slot's rather than its type's: they
    /// vary per slot, as a domain does. Empty for any other ValueType.
    pub options: Vec<OptionId>,
    /// [`Carrier::Code`] for an input whose code calls what it reads (a Brick's): it takes a
    /// function, and data as a constant function of it.
    pub carrier: Carrier,
}

/// The part of an output the compiled code depends on.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct OutputSlotContract {
    pub id: SlotId,
    pub role: Option<Role>,
    /// The generic parameter its leaf's ValueType is the binding of, an input naming it: a Mix's
    /// `T`, an image Output of the colour its Input is bound to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generic: Option<Generic>,
    pub content: OutputContent,
}

/// What an output gives: values of a leaf type, a Bundle whose members
/// are outputs of their own, or what generic inputs received - one of them
/// as it is, or the columns of a second added to the first.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum OutputContent {
    /// One leaf, or one per dimension, as [`InputContent::Leaf`].
    Leaf(Box<ByDimension<LeafOutput>>),
    Bundle(BundleContract<OutputSlotContract>),
    SameAs(SameAsInput),
    ColumnsAdded(ColumnsAdded),
}

/// An output of the type a generic input is bound to, each of its parts
/// produced as that input received the same part (`ProducedEncoding::SameAs`): a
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

/// What a leaf part of an output produces, at its path.
pub type LeafProduction = (MemberPath, ProducedEncoding);

/// What a leaf part of an input accepts, at its path: its encodings, and the storage it requires.
pub type LeafAcceptance = (MemberPath, AcceptedEncodings, Option<StorageRequirement>);

#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct LeafOutput {
    pub slot_type: LeafType,
    /// `AtRuntime` when known only from the data (`LoadImage` of a file of
    /// unknown colour space): the data carries it, and a conversion reads it
    /// at runtime.
    pub encoding: ProducedEncoding,
    /// Values outside it are never produced.
    pub domain: Option<Domain>,
    /// An Enum's options; empty for any other ValueType.
    pub options: Vec<OptionId>,
    /// [`Carrier::Code`] for a function its reader composes into its own code (a Brick's).
    pub carrier: Carrier,
}

impl LeafOutput {
    /// Of `slot_type`, `encoding` as it says, data of any value.
    pub fn new(slot_type: LeafType, encoding: ProducedEncoding) -> Self {
        Self {
            slot_type,
            encoding,
            domain: None,
            options: Vec::new(),
            carrier: Carrier::Data,
        }
    }

    /// A function of `slot_type` its reader composes into its own code (a Brick's), its code
    /// computing it in `encoding`.
    pub fn computed_by_code(slot_type: LeafType, encoding: impl Into<CodeEncoding>) -> Self {
        let produced = match encoding.into() {
            CodeEncoding::Fixed(encoding) => ProducedEncoding::Fixed(Held::Value(encoding)),
            // Its alpha is its type's: premultiplied where it has one.
            CodeEncoding::ColorSpaceAtRuntime { .. } => ProducedEncoding::AtRuntime,
        };
        Self {
            carrier: Carrier::Code,
            ..Self::new(slot_type, produced)
        }
    }

    /// The encoding its code computes in, for one computed by code
    /// ([`Self::computed_by_code`]); `None` for data.
    pub fn code_encoding(&self) -> Option<CodeEncoding> {
        match (self.carrier, &self.encoding) {
            (Carrier::Code, ProducedEncoding::Fixed(Held::Value(encoding))) => {
                Some(CodeEncoding::Fixed(*encoding))
            }
            (Carrier::Code, ProducedEncoding::AtRuntime)
                if *self.slot_type.value_type() == ValueType::Color =>
            {
                Some(CodeEncoding::ColorSpaceAtRuntime {
                    alpha: if self.slot_type.wrappers().with_alpha {
                        AlphaEncoding::Premultiplied
                    } else {
                        AlphaEncoding::Opaque
                    },
                })
            }
            (Carrier::Code | Carrier::Data, _) => None,
        }
    }
}

impl LeafInput {
    /// The encoding its code reads values in, for one whose code calls what it reads
    /// ([`InputSlotContract::carried_as_code`]); `None` for data.
    pub fn code_encoding(&self) -> Option<CodeEncoding> {
        match (self.carrier, &self.encodings) {
            (Carrier::Code, AcceptedEncodings::List(encodings)) => match encodings.as_slice() {
                [encoding] => Some(CodeEncoding::Fixed(*encoding)),
                _ => None,
            },
            (Carrier::Code, AcceptedEncodings::Color(colors)) => colors.code_encoding(),
            (Carrier::Code | Carrier::Data, _) => None,
        }
    }
}

/// How the values of a leaf slot travel on a wire. Declared on the slot, beside the compiler's
/// `PinType`, since `plug` decides before any HirNode exists (`329-Functions Across Calls.md`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
pub enum Carrier {
    /// As data, stored where they are produced.
    #[default]
    Data,
    /// As code - a ValueFunction - which the reader's code calls: never data, so a single value
    /// of it reaches only an input of code (`plug`'s `Refusal::SingleValueOfCode`), a function
    /// of a position an image once baked.
    Code,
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
    /// The name its type is known by ([`Bundle::named`]).
    named: Option<NamedTable>,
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
/// [`Self::verify`]; a caller declaring its own HirNodes re-classifies them as
/// internal.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
pub struct Signature {
    pub inputs: Vec<InputSlotContract>,
    pub outputs: Vec<OutputSlotContract>,
}

impl InputSlotContract {
    /// An input of `slot_type` accepting `encodings`, best first, in any format, with no role,
    /// domain or condition.
    pub fn new(id: SlotId, slot_type: LeafType, encodings: AcceptedEncodings) -> Self {
        Self::of_leaves(
            id,
            ByDimension::Same(LeafInput {
                slot_type,
                encodings,
                storage: None,
                same_encoding_as: None,
                domain: None,
                options: Vec::new(),
                carrier: Carrier::Data,
            }),
        )
    }

    /// An input of `leaves`: one, or one per dimension.
    pub fn of_leaves(id: SlotId, leaves: ByDimension<LeafInput>) -> Self {
        Self::with_content(id, InputContent::Leaf(Box::new(leaves)))
    }

    /// It read by code calling what it reads (a Brick's input): it takes a function, and data as
    /// a constant function of it, read in the one encoding each leaf accepts
    /// ([`LeafInput::code_encoding`]). An internal error on a leaf accepting several.
    pub fn carried_as_code(mut self) -> Result<Self> {
        for leaf in self.leaves_mut() {
            leaf.carrier = Carrier::Code;
            if leaf.code_encoding().is_none() {
                return Err(utils::internal_error!(
                    "an input read by code accepts {:?}, not the one encoding its code reads",
                    leaf.encodings
                ));
            }
        }
        Ok(self)
    }

    /// A Bundle input of `members`.
    pub fn bundle(id: SlotId, members: BundleContract<InputSlotContract>) -> Self {
        Self::with_content(id, InputContent::Bundle(members))
    }

    /// An input taking a scene, called as a function of `signature`.
    pub fn function(id: SlotId, signature: FunctionSignature) -> Self {
        Self::with_content(id, InputContent::Function(Arc::new(signature)))
    }

    /// The signature it calls the scene fed to it with, for one taking a scene as a function.
    pub fn function_signature(&self) -> Option<&FunctionSignature> {
        match &self.content {
            InputContent::Function(signature) => Some(signature),
            InputContent::Leaf(_) | InputContent::Bundle(_) => None,
        }
    }

    fn with_content(id: SlotId, content: InputContent) -> Self {
        Self {
            id,
            role: None,
            used_when: None,
            compile_time: false,
            generic: None,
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

    /// Each of its leaves reading stored data as `storage` says. Nothing for a Bundle, whose
    /// members say it for themselves.
    pub fn with_storage(mut self, storage: StorageRequirement) -> Self {
        if let InputContent::Leaf(leaves) = &mut self.content {
            for leaf in leaves.iter_mut() {
                leaf.storage = Some(storage.clone());
            }
        }
        self
    }

    /// A Bundle made [`generic`](Self::generic) by subtype: bound to any subtype of its declared
    /// type wired into it.
    pub fn generic(self) -> Self {
        Self {
            generic: Some(Genericity::Subtype),
            ..self
        }
    }

    /// Made of the type `generic` is bound to: its declared ValueType stands for it until a
    /// placement binds it.
    pub fn generic_over(self, generic: Generic) -> Self {
        Self {
            generic: Some(Genericity::Parameter(generic)),
            ..self
        }
    }

    /// Whether a placement binds its type ([`Self::generic`]).
    pub fn is_generic(&self) -> bool {
        self.generic.is_some()
    }

    /// The generic parameter it names, if any.
    pub fn parameter(&self) -> Option<&Generic> {
        match &self.generic {
            Some(Genericity::Parameter(generic)) => Some(generic),
            Some(Genericity::Subtype) | None => None,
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

    /// What its values travel as, the same in each dimension; `None` for a Bundle.
    pub fn carrier(&self) -> Option<Carrier> {
        self.leaves().next().map(|leaf| leaf.carrier)
    }

    /// Its one leaf: `None` for a Bundle, and for one following the dimension, whose leaf is a
    /// placement's ([`Self::leaf_in`]).
    pub fn leaf(&self) -> Option<&LeafInput> {
        match &self.content {
            InputContent::Leaf(leaves) => match leaves.as_ref() {
                ByDimension::Same(leaf) => Some(leaf),
                ByDimension::Each(_) => None,
            },
            InputContent::Bundle(_) | InputContent::Function(_) => None,
        }
    }

    /// [`Self::leaf`], to change it.
    pub fn leaf_mut(&mut self) -> Option<&mut LeafInput> {
        match &mut self.content {
            InputContent::Leaf(leaves) => match leaves.as_mut() {
                ByDimension::Same(leaf) => Some(leaf),
                ByDimension::Each(_) => None,
            },
            InputContent::Bundle(_) | InputContent::Function(_) => None,
        }
    }

    /// Its leaf as a placement binding `dimension` reads it: its one leaf, or its leaf of
    /// `dimension` for one following the dimension. `None` for a Bundle.
    pub fn leaf_in(&self, dimension: Dimension) -> Option<&LeafInput> {
        match &self.content {
            InputContent::Leaf(leaves) => Some(leaves.get(dimension)),
            InputContent::Bundle(_) | InputContent::Function(_) => None,
        }
    }

    /// Each of its leaves: its one leaf, or both of one following the dimension. None for a
    /// Bundle.
    pub fn leaves(&self) -> impl Iterator<Item = &LeafInput> {
        let leaves = match &self.content {
            InputContent::Leaf(leaves) => Some(leaves.iter()),
            InputContent::Bundle(_) | InputContent::Function(_) => None,
        };
        leaves.into_iter().flatten()
    }

    /// [`Self::leaves`], to change what they share.
    pub fn leaves_mut(&mut self) -> impl Iterator<Item = &mut LeafInput> {
        let leaves = match &mut self.content {
            InputContent::Leaf(leaves) => Some(leaves.iter_mut()),
            InputContent::Bundle(_) | InputContent::Function(_) => None,
        };
        leaves.into_iter().flatten()
    }

    /// The leaf a value set on it is held in (`Self::held_value_type`): its one leaf, or its 3D
    /// one for one following the dimension, which a flip of dimension loses nothing of. `None` for
    /// a Bundle.
    pub fn held_leaf(&self) -> Option<&LeafInput> {
        self.leaf_in(Dimension::Three)
    }

    /// Whether its type names a ValueType without its dimension: a leaf per dimension.
    pub fn follows_dimension(&self) -> bool {
        match &self.content {
            InputContent::Leaf(leaves) => leaves.follows_dimension(),
            InputContent::Bundle(_) | InputContent::Function(_) => false,
        }
    }

    /// Its type where no placement binds it, derived from its content: a Bundle's from its
    /// members; a generic input's its declared one, the bound of what a placement binds it to;
    /// one following the dimension's in `Dimension::default()`, the dimension a placement binds
    /// where nothing wired says otherwise. A placement's is [`Self::bound_type`].
    // TODO(Slots) built anew on each call, a Bundle's from each of its
    // members, and the editor calls it per pin per frame (`Family::of`):
    // build it once per contract if it ever costs.
    pub fn slot_type(&self) -> SlotType {
        match &self.content {
            InputContent::Leaf(leaves) => {
                SlotType::Leaf(leaves.get(Dimension::default()).slot_type.clone())
            }
            InputContent::Bundle(bundle) => bundle.slot_type(),
            InputContent::Function(signature) => SlotType::Function(signature.clone()),
        }
    }

    /// What each of its leaf parts accepts, and the format it requires, in the order and with
    /// the paths of `SlotType::leaves`: itself when a leaf.
    pub fn leaf_accepts(&self) -> Vec<LeafAcceptance> {
        let mut leaves = Vec::new();
        for_each_leaf(self, &mut |ids, leaf: &LeafInput, _| {
            leaves.push((
                MemberPath::from_ids(ids),
                leaf.encodings.clone(),
                leaf.storage.clone(),
            ));
        });
        leaves
    }
}

impl SlotTree for InputSlotContract {
    type Leaf = LeafInput;
    type Member = InputSlotContract;
    fn split(&self) -> Split<'_, Self> {
        match &self.content {
            // A placement binds the dimension of one following it: its leaf where none does.
            InputContent::Leaf(leaves) => Split::Leaf(leaves.get(Dimension::default())),
            InputContent::Bundle(bundle) => Split::Bundle {
                members: &bundle.members,
                optional: bundle.optional,
            },
            // A scene called as a function: no data, so no leaf.
            InputContent::Function(_) => Split::Bundle {
                members: &[],
                optional: false,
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
    pub fn new(id: SlotId, slot_type: LeafType, encoding: ProducedEncoding) -> Self {
        Self::of_leaves(id, ByDimension::Same(LeafOutput::new(slot_type, encoding)))
    }

    /// An output of `slot_type` storing its data as `stored` says.
    pub fn stored(id: SlotId, slot_type: LeafType, stored: Stored) -> Self {
        Self::holding(id, slot_type, Held::Stored(stored))
    }

    /// An output of `slot_type` holding what `held` says.
    pub fn holding(id: SlotId, slot_type: LeafType, held: Held) -> Self {
        Self::new(id, slot_type, ProducedEncoding::Fixed(held))
    }

    /// A function of `slot_type` its reader composes into its own code, computed in `encoding`
    /// ([`LeafOutput::computed_by_code`]).
    pub fn computed_by_code(
        id: SlotId,
        slot_type: LeafType,
        encoding: impl Into<CodeEncoding>,
    ) -> Self {
        Self::of_leaves(
            id,
            ByDimension::Same(LeafOutput::computed_by_code(slot_type, encoding)),
        )
    }

    /// An output of `leaves`: one, or one per dimension.
    pub fn of_leaves(id: SlotId, leaves: ByDimension<LeafOutput>) -> Self {
        Self {
            id,
            role: None,
            generic: None,
            content: OutputContent::Leaf(Box::new(leaves)),
        }
    }

    /// A column of a Table, of `slot_type`, stored as `stored` says, its values in `domain`
    /// where its maker knows one (an `element_id`, never negative).
    pub fn column(id: SlotId, slot_type: LeafType, stored: Stored, domain: Option<Domain>) -> Self {
        let mut leaf = LeafOutput::new(slot_type, ProducedEncoding::stored(stored));
        leaf.domain = domain;
        Self::of_leaves(id, ByDimension::Same(leaf))
    }

    /// A Bundle output of `members`.
    pub fn bundle(id: SlotId, members: BundleContract<OutputSlotContract>) -> Self {
        Self {
            id,
            role: None,
            generic: None,
            content: OutputContent::Bundle(members),
        }
    }

    /// An output of what the generic `input` received.
    pub fn same_as(id: SlotId, input: &InputSlotContract) -> Self {
        Self {
            id,
            role: None,
            generic: None,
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
            generic: None,
            content: OutputContent::ColumnsAdded(ColumnsAdded {
                declared: base.declared.with_columns_of(&columns_from.declared)?,
                base,
                columns_from,
            }),
        })
    }

    /// An output `declared` an image of `Radiance`, of the colour ValueType the generic parameter
    /// `input` names is bound to, of its own form and alpha, in whatever encoding its data carries
    /// (`ProducedEncoding::AtRuntime`) rather than the one `input` received: a graph scene's image Output
    /// fed from its image Input through UiNodes that may convert what they pass on. Of no
    /// parameter for an input naming none.
    pub fn value_type_of(id: SlotId, input: &InputSlotContract, declared: LeafType) -> Self {
        Self {
            generic: input.parameter().cloned(),
            ..Self::new(id, declared, ProducedEncoding::AtRuntime)
        }
    }

    /// Made of the type `generic` is bound to: its declared leaf stands for it until a placement
    /// binds it.
    pub fn generic_over(self, generic: Generic) -> Self {
        Self {
            generic: Some(generic),
            ..self
        }
    }

    pub fn with_role(self, role: Role) -> Self {
        Self {
            role: Some(role),
            ..self
        }
    }

    /// What its values travel as, the same in each dimension; `None` for a Bundle, or what inputs
    /// received.
    pub fn carrier(&self) -> Option<Carrier> {
        self.leaves().next().map(|leaf| leaf.carrier)
    }

    /// Its one leaf: `None` for a Bundle, what inputs received, and one following the dimension,
    /// whose leaf is a placement's ([`Self::leaf_in`]).
    pub fn leaf(&self) -> Option<&LeafOutput> {
        match &self.content {
            OutputContent::Leaf(leaves) => match leaves.as_ref() {
                ByDimension::Same(leaf) => Some(leaf),
                ByDimension::Each(_) => None,
            },
            OutputContent::Bundle(_)
            | OutputContent::SameAs(_)
            | OutputContent::ColumnsAdded(_) => None,
        }
    }

    /// [`Self::leaf`], to change it.
    pub fn leaf_mut(&mut self) -> Option<&mut LeafOutput> {
        match &mut self.content {
            OutputContent::Leaf(leaves) => match leaves.as_mut() {
                ByDimension::Same(leaf) => Some(leaf),
                ByDimension::Each(_) => None,
            },
            OutputContent::Bundle(_)
            | OutputContent::SameAs(_)
            | OutputContent::ColumnsAdded(_) => None,
        }
    }

    /// Its leaf as a placement binding `dimension` reads it: its one leaf, or its leaf of
    /// `dimension` for one following the dimension. `None` for a Bundle, or what inputs received.
    pub fn leaf_in(&self, dimension: Dimension) -> Option<&LeafOutput> {
        match &self.content {
            OutputContent::Leaf(leaves) => Some(leaves.get(dimension)),
            OutputContent::Bundle(_)
            | OutputContent::SameAs(_)
            | OutputContent::ColumnsAdded(_) => None,
        }
    }

    /// Each of its leaves: its one leaf, or both of one following the dimension. None for a
    /// Bundle, or what inputs received.
    pub fn leaves(&self) -> impl Iterator<Item = &LeafOutput> {
        let leaves = match &self.content {
            OutputContent::Leaf(leaves) => Some(leaves.iter()),
            OutputContent::Bundle(_)
            | OutputContent::SameAs(_)
            | OutputContent::ColumnsAdded(_) => None,
        };
        leaves.into_iter().flatten()
    }

    /// [`Self::leaves`], to change what they share.
    pub fn leaves_mut(&mut self) -> impl Iterator<Item = &mut LeafOutput> {
        let leaves = match &mut self.content {
            OutputContent::Leaf(leaves) => Some(leaves.iter_mut()),
            OutputContent::Bundle(_)
            | OutputContent::SameAs(_)
            | OutputContent::ColumnsAdded(_) => None,
        };
        leaves.into_iter().flatten()
    }

    /// Whether its type names a ValueType without its dimension: a leaf per dimension.
    pub fn follows_dimension(&self) -> bool {
        match &self.content {
            OutputContent::Leaf(leaves) => leaves.follows_dimension(),
            OutputContent::Bundle(_)
            | OutputContent::SameAs(_)
            | OutputContent::ColumnsAdded(_) => false,
        }
    }

    /// Its type where no placement binds it, derived from its content: a Bundle's from its
    /// members, what a generic input received its declared type, and one following the dimension
    /// its type in `Dimension::default()`, as [`InputSlotContract::slot_type`]. A placement's is
    /// [`Self::bound_type`].
    pub fn slot_type(&self) -> SlotType {
        match &self.content {
            OutputContent::Leaf(leaves) => {
                SlotType::Leaf(leaves.get(Dimension::default()).slot_type.clone())
            }
            OutputContent::Bundle(bundle) => bundle.slot_type(),
            OutputContent::SameAs(same_as) => same_as.declared.clone(),
            OutputContent::ColumnsAdded(columns_added) => columns_added.declared.clone(),
        }
    }

    /// What each of its leaf parts produces, in the order and with the paths of `SlotType::leaves`, where no placement binds it ([`Self::slot_type`]): itself
    /// when a leaf, and each part of what generic inputs received as the input it comes from
    /// received it. A placement's is [`Self::bound_leaf_produces`].
    pub fn leaf_produces(&self) -> Vec<LeafProduction> {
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
            OutputContent::Leaf(_) | OutputContent::Bundle(_) => {}
        }
        let mut leaves = Vec::new();
        for_each_leaf(self, &mut |ids, leaf: &LeafOutput, _| {
            leaves.push((MemberPath::from_ids(ids), leaf.encoding.clone()));
        });
        leaves
    }
}

/// Each part of `slot_type`, produced as the input `input` received the
/// same part: what an output the same as `input` gives.
pub fn same_as_produces(slot_type: &SlotType, input: &SlotId) -> Vec<LeafProduction> {
    slot_type
        .leaves()
        .into_iter()
        .map(|(path, _)| (path, ProducedEncoding::SameAs(input.clone())))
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
) -> Vec<LeafProduction> {
    let added_ids: Vec<&SlotId> = match added_type {
        SlotType::Bundle { bundle, .. } => {
            bundle.members().iter().map(|member| &member.id).collect()
        }
        SlotType::Leaf(_) | SlotType::Function(_) => Vec::new(),
    };
    slot_type
        .leaves()
        .into_iter()
        .map(|(path, _)| {
            let from = match path.split_first() {
                Some((id, _)) if added_ids.contains(&id) => columns_from,
                Some(_) | None => base,
            };
            (path, ProducedEncoding::SameAs(from.clone()))
        })
        .collect()
}

impl SlotTree for OutputSlotContract {
    type Leaf = LeafOutput;
    type Member = OutputSlotContract;
    fn split(&self) -> Split<'_, Self> {
        match &self.content {
            // As an input's ([`InputSlotContract::split`]).
            OutputContent::Leaf(leaves) => Split::Leaf(leaves.get(Dimension::default())),
            OutputContent::Bundle(bundle) => Split::Bundle {
                members: &bundle.members,
                optional: bundle.optional,
            },
            OutputContent::SameAs(_) | OutputContent::ColumnsAdded(_) => Split::Unbound,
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
            named: None,
        })
    }

    /// It, its type known as `named`.
    pub fn named(self, named: NamedTable) -> Self {
        Self {
            named: Some(named),
            ..self
        }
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
                self.named,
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
    #[serde(default)]
    named: Option<NamedTable>,
}

impl<Slot: SlotContract> TryFrom<BundleContractParts<Slot>> for BundleContract<Slot> {
    type Error = utils::Error;
    fn try_from(parts: BundleContractParts<Slot>) -> Result<Self> {
        Ok(Self {
            optional: parts.optional,
            named: parts.named,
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
    /// value is unknown - `None`: a wire feeds it - or of another ValueType than its condition
    /// reads counts as holding: the input it conditions counts as used while it may be.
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::val_bool::BoolValue;
    use crate::val_enum::EnumValue;
    use crate::{Encoding, Stored, ValueType};

    pub(super) fn id(text: &str) -> SlotId {
        SlotId::new(text).unwrap()
    }

    pub(super) fn number(name: &str) -> InputSlotContract {
        InputSlotContract::new(
            id(name),
            LeafType::single(ValueType::Number),
            AcceptedEncodings::List(vec![Encoding::Number]),
        )
    }

    pub(super) fn image_output(name: &str) -> OutputSlotContract {
        OutputSlotContract::stored(id(name), LeafType::COLOR_IMAGE, Stored::SRGB_U8_STRAIGHT)
    }

    pub(super) fn signature(inputs: Vec<InputSlotContract>) -> Signature {
        Signature {
            inputs,
            outputs: vec![image_output("image")],
        }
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
    fn a_bundle_refuses_members_sharing_an_id() {
        assert!(BundleContract::new(vec![number("x"), number("x")], false).is_err());
        assert!(BundleContract::<InputSlotContract>::new(vec![], false).is_err());
    }
}
