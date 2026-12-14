//! What a placement makes of its scene's generic slots: an output declared the same as an input
//! (`OutputContent::SameAs`) is what that input received. A type is bound when a UiNode is placed
//! (`Interface::bind`), from the types of the outputs wired in: the call needs its pins' types to
//! be wired at all, and a compiled scene is compiled once per set of bound types. A generic input
//! is a Bundle (any Table holding its members), or a slot naming a generic parameter (`T`,
//! `KeyframeTable<T>`), every slot naming it bound to the same type within its bound - "any
//! colour" (a `Color` or `Radiance`, one value or an image), anything `Interpolable` but a colour -
//! and, for slots of code, to one encoding (`Interface::bind`), solved from what arrives
//! (`Arriving`). The encodings the other parts are produced in are resolved later, after expansion
//! (`resolve_produced`). See `260-Generic Interfaces.md`.

use crate::prelude::Value;
use crate::{
    AcceptedEncodings, AlphaEncoding, Application, Carrier, CodeEncoding, Conversion, Dimension,
    Encoding, Generic, GenericBound, GenericName, Genericity, Held, InputSlotContract, Interface,
    KeyframeTable, LeafAcceptance, LeafProduction, LeafType, LiftedAlpha, MemberPath,
    OutputContent, OutputSlotContract, ParameterBindings, ProducedEncoding,
    ResolvedValueConversion, SlotId, SlotPath, SlotType, ValueType, columns_added_produces,
    nearest_code_encoding, row_function_type, same_as_produces,
};
use std::collections::BTreeMap;
use utils::{Error, OptionExt, Result, ResultExt, internal_error, user_error};

/// The types a placement binds its scene's generic inputs to
/// (`InputSlotContract::generic`), and the inputs whose code applies a function wired into them
/// by type (`Application`): each the type of what is wired into it, and the dimension of a scene
/// generic over it (`InputSlotContract::follows_dimension`). Empty for a scene with none of them. A
/// scene is compiled once per set of bound types.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
pub struct BoundTypes {
    types: BTreeMap<SlotId, SlotType>,
    /// `None` for a scene with no slot following the dimension.
    dimension: Option<Dimension>,
    /// What each generic parameter its slots name is bound to.
    parameters: BTreeMap<GenericName, BoundParameter>,
    /// The encoding of the function wired into each input applying it by the domain rule
    /// (`Application::ByDomainRule`), which its UiNode computes in ([`Interface::placement`]).
    pub(crate) applied_encodings: BTreeMap<SlotId, CodeEncoding>,
    /// The subject whose alpha its UiNode's colours carry on, if any
    /// ([`Interface::forwards_alpha_through`]): decided once, by [`Interface::placement`], and
    /// read by everything wiring and compiling its UiNode.
    pub(crate) alpha_forwarding: Option<AlphaForwarding>,
}

/// A subject whose alpha a placement forwards: its code reads straight the colour lifted into it,
/// converted as `straight_read_conversion` says, and its UiNode's colours carry the colour's alpha
/// on. See `slots::AppliedInput::straight_read_conversion`.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct AlphaForwarding {
    pub subject: SlotId,
    /// What the code reads of the colour, read straight: the ValueType step and the fit of the
    /// wire into the subject, as the wire chose them (`Arriving::conversion`), applied where its
    /// code reads it, past the alpha.
    pub straight_read_conversion: ResolvedValueConversion,
}

/// What a placement binds a generic parameter to.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum BoundParameter {
    /// A ValueType, for a parameter only slots of data name.
    Data(ValueType),
    /// An encoding, of the ValueType it is bound to, which every slot of code naming it shares
    /// ([`Interface::bind`]).
    Code(Encoding),
}

impl BoundParameter {
    pub fn value_type(&self) -> ValueType {
        match self {
            BoundParameter::Data(value_type) => *value_type,
            BoundParameter::Code(encoding) => encoding.value_type(),
        }
    }
}

/// What arrives into an input: the type of what is wired whole into it, and its encoding where it
/// is known before it runs (`OutputSlotContract::arriving_encoding`); `None` for one known only as
/// it runs, or one produced as an input of its UiNode received it.
#[derive(Clone, PartialEq, Debug)]
pub struct Arriving {
    pub slot_type: SlotType,
    pub encoding: Option<CodeEncoding>,
    /// The conversion the wire bringing it chose; `None` where it chose none - each part at its
    /// default - or where no wire brings it. What a subject forwarding its alpha reads of the
    /// colour lifted into it ([`AlphaForwarding::straight_read_conversion`]).
    pub conversion: Option<Conversion>,
}

impl Arriving {
    /// Of `slot_type`, in an encoding not known before it runs, or a Bundle, of no encoding of its
    /// own.
    pub fn encoding_unknown(slot_type: SlotType) -> Self {
        Self {
            slot_type,
            encoding: None,
            conversion: None,
        }
    }
}

impl BoundTypes {
    /// The one generic input `input` bound to `bound`, as `Interface::bind`
    /// would bind it: for a HirNode checking a function against the Table
    /// it is placed on.
    pub fn binding(input: SlotId, bound: SlotType) -> Self {
        Self {
            types: BTreeMap::from([(input, bound)]),
            ..Self::default()
        }
    }

    /// The dimension its scene's slots following the dimension are bound to:
    /// `Dimension::default()` where nothing wired says otherwise.
    pub fn dimension(&self) -> Dimension {
        self.dimension.unwrap_or_default()
    }

    /// It, `input` bound to `bound` too.
    pub fn insert(&mut self, input: SlotId, bound: SlotType) {
        self.types.insert(input, bound);
    }

    pub fn is_empty(&self) -> bool {
        self.types.is_empty() && self.dimension.is_none() && self.parameters.is_empty()
    }

    /// The encoding the generic parameter `name` is bound to, which every slot of code naming it
    /// shares; `None` for a parameter no slot of code names.
    pub fn parameter_encoding(&self, name: &GenericName) -> Option<Encoding> {
        match self.parameters.get(name)? {
            BoundParameter::Data(_) => None,
            BoundParameter::Code(encoding) => Some(*encoding),
        }
    }

    /// The encoding of the function wired into `input`, which applies it by the domain rule;
    /// `None` for an input applying nothing so.
    pub fn applied_encoding(&self, input: &SlotId) -> Option<CodeEncoding> {
        self.applied_encodings.get(input).copied()
    }

    /// The subject whose alpha its UiNode's colours carry on, if any.
    pub fn alpha_forwarding(&self) -> Option<&AlphaForwarding> {
        self.alpha_forwarding.as_ref()
    }

    /// What its input or member `input` does with the alpha of a colour lifted into it: forwards
    /// it where it is the subject whose alpha the placement forwards, wired whole.
    pub fn lifted_alpha(&self, input: &SlotPath) -> LiftedAlpha {
        let is_the_subject = (self.alpha_forwarding.as_ref())
            .is_some_and(|forwarding| forwarding.subject == input.slot);
        if is_the_subject && input.member.is_root() {
            LiftedAlpha::Forwarded
        } else {
            LiftedAlpha::Removed
        }
    }

    /// The ValueType the generic parameter `name` is bound to; `None` for a parameter its scene's
    /// slots do not name.
    pub fn parameter(&self, name: &GenericName) -> Option<ValueType> {
        self.parameters.get(name).map(BoundParameter::value_type)
    }

    /// The type the generic input `input` is bound to.
    pub fn type_of(&self, input: &SlotId) -> Option<&SlotType> {
        self.types.get(input)
    }

    /// [`Self::type_of`], where `input` must be bound: an internal error
    /// otherwise.
    pub fn require(&self, input: &SlotId) -> Result<&SlotType> {
        self.type_of(input)
            .with_internal_context(|| format!("the generic input `{input}` is not bound"))
    }
}

impl FromIterator<(SlotId, SlotType)> for BoundTypes {
    fn from_iter<I: IntoIterator<Item = (SlotId, SlotType)>>(bindings: I) -> Self {
        Self {
            types: bindings.into_iter().collect(),
            ..Self::default()
        }
    }
}

impl Interface {
    pub fn is_generic(&self) -> bool {
        self.inputs.iter().any(|input| input.contract.is_generic())
    }

    /// Whether one of its slots follows the dimension (`InputSlotContract::follows_dimension`).
    pub fn follows_dimension(&self) -> bool {
        (self.inputs.iter()).any(|input| input.contract.follows_dimension())
            || (self.outputs.iter()).any(|output| output.contract.follows_dimension())
    }

    /// `None` for an interface following no dimension; else `placed_in`, the dimension of the
    /// scene placing it where it has one (a particle scene's), or the dimension of what is wired
    /// into its dimension-following inputs, `Dimension::default()` when nothing is; errs when two
    /// disagree.
    pub fn bound_dimension(
        &self,
        placed_in: Option<Dimension>,
        wired: impl Fn(&SlotId) -> Option<SlotType>,
    ) -> Result<Option<Dimension>> {
        if !self.follows_dimension() {
            return Ok(None);
        }
        if placed_in.is_some() {
            return Ok(placed_in);
        }
        let mut wired_dimension: Option<(Dimension, &SlotId)> = None;
        for input in &self.inputs {
            let contract = &input.contract;
            if !contract.follows_dimension() {
                continue;
            }
            // Either dimension's type names the same parts by their family.
            let Some(leaf) = contract.leaf_in(Dimension::default()) else {
                continue;
            };
            let Some(dimension) = (wired(&contract.id).as_ref())
                .and_then(SlotType::as_leaf)
                .and_then(|wired| wired.dimension_bound_into(&leaf.slot_type))
            else {
                continue;
            };
            match wired_dimension {
                Some((other, other_input)) if other != dimension => {
                    return Err(user_error!(
                        "'{other_input}' is wired a {} value and '{}' a {} one",
                        other.label(),
                        contract.id,
                        dimension.label()
                    )
                    .fix("wire values of one dimension into it"));
                }
                Some(_) => {}
                None => wired_dimension = Some((dimension, &contract.id)),
            }
        }
        Ok(Some(
            wired_dimension.map_or_else(Dimension::default, |(dimension, _)| dimension),
        ))
    }

    /// Binds each generic input to the type of what `arriving` says is wired whole into it: a
    /// Bundle generic by subtype to that type; each generic parameter to the ValueType what is
    /// wired into the slots naming it binds it to, what its bound admits not converted into it
    /// (`Self::bound_parameters`), its bound's unbound one when nothing is wired - and, for
    /// one slots of code name, to one encoding every slot of it shares: the one arriving into the
    /// first slot of it, in declaration order, that a wire feeds a value of known encoding - the
    /// other slots converted into it, its outputs produced in it - else the one a value set on its
    /// first slot is stored in, each as near as code reads it (`nearest_code_encoding`); and its
    /// dimension-following slots as [`Self::bound_dimension`] says, `placed_in` the dimension of
    /// the scene placing it where it has one. Errs, as the user's, on a generic Bundle wired
    /// nothing, a type its declared one is no supertype of, a type a parameter's bound neither
    /// admits nor converts into its binding, or two slots of one parameter wired two types its
    /// bound admits.
    pub fn bind(
        &self,
        placed_in: Option<Dimension>,
        arriving: impl Fn(&SlotId) -> Option<Arriving>,
    ) -> Result<BoundTypes> {
        let wired = |input: &SlotId| arriving(input).map(|arriving| arriving.slot_type);
        let mut types = BTreeMap::new();
        let parameters = self.bound_parameters(&wired)?;
        for input in self.inputs.iter().map(|input| &input.contract) {
            let Some(genericity) = &input.generic else {
                continue;
            };
            let declared = input.slot_type();
            match genericity {
                Genericity::Parameter(generic) => {
                    let binding = (parameters.get(&generic.name).copied())
                        .with_internal_context(|| format!("`{}` was not bound", generic.name))?;
                    types.insert(
                        input.id.clone(),
                        bound_to(&declared, generic.bound, binding)?,
                    );
                    continue;
                }
                // Bound once the Table it is called on is, below.
                Genericity::CalledOnRowsOf(_) => continue,
                Genericity::Subtype => {}
            }
            let Some(bound) = wired(&input.id) else {
                return Err(user_error!(
                    "nothing is wired into '{}', which takes any {declared}",
                    input.id
                )
                .fix(format!("wire a {declared} into it")));
            };
            if !bound.is_subtype_of(&declared) {
                return Err(user_error!(
                    "'{}' takes a {declared}, but a {bound} is wired into it",
                    input.id
                )
                .fix(format!("wire a {declared} into it")));
            }
            types.insert(input.id.clone(), bound);
        }
        for input in self.inputs.iter().map(|input| &input.contract) {
            let (Some(table), Some(leaf)) = (input.table_input_called_on(), input.leaf()) else {
                continue;
            };
            let function = match types.get(table).and_then(SlotType::as_table) {
                Some(rows) => row_function_type(&rows, &leaf.slot_type),
                None => None,
            };
            let bound = match function {
                Some(function) => function,
                // Its declared single value while no Table, or one of no column, is there to read.
                None => leaf.slot_type.clone(),
            };
            types.insert(input.id.clone(), SlotType::Leaf(bound));
        }
        Ok(BoundTypes {
            types,
            dimension: self.bound_dimension(placed_in, wired)?,
            parameters: self.encoded_parameters(parameters, &arriving)?,
            applied_encodings: BTreeMap::new(),
            alpha_forwarding: None,
        })
    }

    /// The encoding of the function wired into each of its inputs applying it by the domain rule,
    /// at a placement binding `bound_types`, which its UiNode computes in: the one `arriving` gives
    /// for it - a colour in a space known only at runtime kept in it; for one known only as it
    /// runs, the one a value set is stored in, as for a parameter ([`Self::bind`]).
    pub(crate) fn applied_encodings(
        &self,
        bound_types: &BoundTypes,
        arriving: &impl Fn(&SlotId) -> Option<Arriving>,
    ) -> Result<BTreeMap<SlotId, CodeEncoding>> {
        (self.applied_inputs(bound_types).into_iter())
            .filter(|input| input.application == Application::ByDomainRule)
            .map(|input| {
                let value_type = *input.wired.value_type();
                let encoding = match arriving(&input.id).and_then(|arriving| arriving.encoding) {
                    Some(encoding) if encoding.value_type() != value_type => {
                        return Err(internal_error!(
                            "a {value_type:?} function wired into '{}' arrives as a {:?}",
                            input.id,
                            encoding.value_type()
                        ));
                    }
                    Some(CodeEncoding::Fixed(encoding)) => {
                        nearest_code_encoding(&encoding).map(CodeEncoding::from)
                    }
                    // Kept in the space it is computed in, which its producer names.
                    Some(encoding @ CodeEncoding::ColorSpaceAtRuntime { .. }) => Ok(encoding),
                    // A colour's alpha dropped where what is wired has none.
                    None => default_code_encoding(value_type).map(|encoding| {
                        if input.wired.wrappers().with_alpha {
                            encoding.into()
                        } else {
                            encoding.with_alpha(AlphaEncoding::Opaque).into()
                        }
                    }),
                };
                let encoding = encoding.with_context(|| {
                    format!("the encoding of the function wired into '{}'", input.id)
                })?;
                Ok((input.id, encoding))
            })
            .collect()
    }

    /// `parameters`, each one slots of code name bound to the encoding [`Self::bind`] says.
    fn encoded_parameters(
        &self,
        parameters: ParameterBindings,
        arriving: &impl Fn(&SlotId) -> Option<Arriving>,
    ) -> Result<BTreeMap<GenericName, BoundParameter>> {
        let mut bound = BTreeMap::new();
        for (name, value_type) in parameters {
            let slots: Vec<&InputSlotContract> = (self.inputs.iter())
                .map(|input| &input.contract)
                .filter(|contract| {
                    contract
                        .parameter()
                        .is_some_and(|generic| generic.name == name)
                        && contract
                            .leaf()
                            .is_some_and(|leaf| leaf.carrier() == Carrier::Code)
                })
                .collect();
            if slots.is_empty() {
                bound.insert(name, BoundParameter::Data(value_type));
                continue;
            }
            // TODO(Compiler) the encoding most slots of the parameter already share, ties broken
            // by declaration order: no Brick file changes for it, worth it once a Brick has three
            // slots of one `T` (a Select among N); for two it always agrees or ties, and saves a
            // unit multiply or a frame matrix per read.
            // TODO(Color) a colour arriving in a space known only at runtime binds nothing here,
            // so the parameter falls back to the encoding a value set is stored in, converted
            // into on its wire: a parameter's encoding a `CodeEncoding`, its space carried from
            // its producer as the domain rule's is, would keep it.
            let wired = (slots.iter())
                .filter_map(|slot| arriving(&slot.id)?.encoding?.fixed())
                .find(|encoding| encoding.value_type() == value_type);
            let encoding = match wired {
                Some(encoding) => nearest_code_encoding(&encoding),
                None => default_code_encoding(value_type),
            };
            let encoding =
                encoding.with_context(|| format!("the encoding `{name}` is bound to"))?;
            if encoding.value_type() != value_type {
                return Err(internal_error!(
                    "`{name}`, bound to a {value_type:?}, is held by code as a {:?}",
                    encoding.value_type()
                ));
            }
            bound.insert(name, BoundParameter::Code(encoding));
        }
        Ok(bound)
    }

    /// What each generic parameter its inputs name is bound to by what `wired` wires into them
    /// ([`ParameterWires::binding`]). Errs, as the user's, on two wires of ValueTypes its bound
    /// admits that differ, and on a wire it neither admits nor converts into the binding.
    fn bound_parameters(
        &self,
        wired: &impl Fn(&SlotId) -> Option<SlotType>,
    ) -> Result<ParameterBindings> {
        let mut parameters: BTreeMap<&GenericName, ParameterWires> = BTreeMap::new();
        for input in self.inputs.iter().map(|input| &input.contract) {
            let Some(generic) = input.parameter() else {
                continue;
            };
            let wires = parameters
                .entry(&generic.name)
                .or_insert_with(|| ParameterWires {
                    generic,
                    admitted: None,
                    unadmitted: Vec::new(),
                });
            let Some(wired) = wired(&input.id) else {
                continue;
            };
            let value_type = match wire_binding(input, generic, &wired)? {
                WireBinding::Admitted(value_type) => value_type,
                WireBinding::NotAdmitted(leaf) => {
                    wires.unadmitted.push((input, leaf));
                    continue;
                }
            };
            match &wires.admitted {
                Some((other_value_type, other_input, other)) if *other_value_type != value_type => {
                    return Err(user_error!(
                        "'{other_input}' is wired a {other} and '{}' a {wired}, which `{}` cannot both be",
                        input.id,
                        generic.name
                    )
                    .fix("wire values of one type into them"));
                }
                Some(_) => {}
                None => wires.admitted = Some((value_type, &input.id, wired)),
            }
        }
        (parameters.into_iter())
            .map(|(name, wires)| Ok((name.clone(), wires.binding()?)))
            .collect()
    }
}

/// The wires into the slots naming one generic parameter.
struct ParameterWires<'a> {
    generic: &'a Generic,
    /// The first wire of a ValueType its bound admits: that ValueType, its slot and what it
    /// carries.
    admitted: Option<(ValueType, &'a SlotId, SlotType)>,
    /// The wires of a ValueType its bound does not admit, each with its slot.
    unadmitted: Vec<(&'a InputSlotContract, LeafType)>,
}

impl ParameterWires<'_> {
    /// What the parameter is bound to: the ValueType of the wires its bound admits; where it admits
    /// none, what one of the others binds it to ([`GenericBound::binding_for_unadmitted`]), the
    /// first, in slot order, every one of them converts into; else its unbound ValueType. Errs on
    /// a wire its bound admits not that converts into no such binding
    /// ([`GenericBound::admits_converted`]).
    fn binding(&self) -> Result<ValueType> {
        let generic_bound = self.generic.bound;
        let converts_into = |binding: ValueType| {
            (self.unadmitted.iter()).all(|(_, leaf)| generic_bound.admits_converted(leaf, binding))
        };
        // The binding, and the slot whose wire binds it.
        let (binding, binding_slot) = match &self.admitted {
            Some((value_type, slot, _)) => (*value_type, Some(*slot)),
            None => {
                let mut candidates = (self.unadmitted.iter()).map(|(input, leaf)| {
                    let binding = generic_bound.binding_for_unadmitted(*leaf.value_type());
                    (binding, &input.id)
                });
                let first = candidates.clone().next();
                match candidates
                    .find(|(binding, _)| converts_into(*binding))
                    .or(first)
                {
                    Some((binding, slot)) => (binding, Some(slot)),
                    None => (generic_bound.unbound_value_type(), None),
                }
            }
        };
        for (input, leaf) in &self.unadmitted {
            if generic_bound.admits_converted(leaf, binding) {
                continue;
            }
            let wired = SlotType::Leaf(leaf.clone());
            return Err(match binding_slot {
                Some(slot) if *slot != input.id => user_error!(
                    "'{}' is wired a {wired}, which does not convert into the {} '{slot}' binds `{}` to",
                    input.id,
                    binding.label(),
                    self.generic.name
                )
                .fix("wire values of one type into them"),
                _ => wire_refusal(input, self.generic, &wired),
            });
        }
        Ok(binding)
    }
}

/// How a wire into a slot naming a generic parameter takes part in binding it.
enum WireBinding {
    /// Of this ValueType, which its bound admits: it binds the parameter to it.
    Admitted(ValueType),
    /// A leaf its bound does not admit, to be converted into the parameter's binding where
    /// [`GenericBound::admits_converted`] allows it.
    NotAdmitted(LeafType),
}

/// The encoding code holds a value of `value_type` in where nothing wired says another: the one
/// a value set on a slot is stored in, as near as code reads it (`nearest_code_encoding`) - what
/// a generic parameter no wire into its slots binds is bound to. An error for a ValueType no
/// value set holds or code holds no way (a text).
pub fn default_code_encoding(value_type: ValueType) -> Result<Encoding> {
    let stored = Encoding::of_cpu_value(value_type)
        .with_internal_context(|| format!("no value set holds a {value_type:?}"))?;
    nearest_code_encoding(&stored)
}

/// How `wired`, wired into `input`, which names the generic parameter `generic`, takes part in
/// binding it: a leaf binds it to its ValueType where its bound admits it; a named Table
/// (`KeyframeTable<T>`) binds it to its parameter - the ValueType of its values for a Table of the
/// same members known by no name. A user error for a Table its bound admits not, or a leaf wired
/// where a Table is taken, or the other way round.
fn wire_binding(
    input: &InputSlotContract,
    generic: &Generic,
    wired: &SlotType,
) -> Result<WireBinding> {
    if let (SlotType::Leaf(_), SlotType::Leaf(leaf)) = (&input.slot_type(), wired) {
        let value_type = *leaf.value_type();
        return Ok(if generic.bound.admits(value_type) {
            WireBinding::Admitted(value_type)
        } else {
            WireBinding::NotAdmitted(leaf.clone())
        });
    }
    let value_type = match (&input.slot_type(), wired) {
        (SlotType::Bundle { .. }, SlotType::Bundle { bundle, .. }) => {
            bundle.name().map(|named| named.parameter()).or_else(|| {
                (bundle.members().iter())
                    .find(|member| member.id.as_str() == KeyframeTable::VALUE)
                    .and_then(|member| member.slot_type.as_leaf())
                    .map(|leaf| *leaf.value_type())
            })
        }
        (SlotType::Leaf(_), _) | (SlotType::Bundle { .. }, SlotType::Leaf(_)) => None,
    };
    (value_type.filter(|value_type| generic.bound.admits(*value_type)))
        .map(WireBinding::Admitted)
        .ok_or_else(|| wire_refusal(input, generic, wired))
}

/// The user error refusing `wired` into `input`, which names the generic parameter `generic`.
fn wire_refusal(input: &InputSlotContract, generic: &Generic, wired: &SlotType) -> Error {
    let error = user_error!(
        "'{}' takes any {}, but a {wired} is wired into it",
        input.id,
        generic.bound.label()
    );
    let error = match wired.as_leaf() {
        Some(leaf) => generic.bound.explain_refusal(*leaf.value_type(), error),
        None => error,
    };
    if error.fixes().is_empty() {
        error.fix(format!("wire a {} into it", generic.bound.label()))
    } else {
        error
    }
}

/// The encoding code holds a slot in at a placement binding `bound_types`, `declared` the one it
/// declares (`LeafInput::code_encoding`, `LeafOutput::code_encoding`): the one its generic
/// parameter `generic` is bound to (`BoundTypes::parameter_encoding`), for one naming one, else
/// `declared`. `None` for data.
fn bound_code_encoding(
    declared: Option<CodeEncoding>,
    generic: Option<&Generic>,
    bound_types: &BoundTypes,
) -> Result<Option<CodeEncoding>> {
    let Some(declared) = declared else {
        return Ok(None);
    };
    match generic {
        Some(generic) => (bound_types.parameter_encoding(&generic.name))
            .with_internal_context(|| format!("`{}` is bound to no encoding", generic.name))
            .map(|encoding| Some(CodeEncoding::Fixed(encoding))),
        None => Ok(Some(declared)),
    }
}

/// `declared`, a slot naming a parameter of `bound`, once it is bound to `binding`: a leaf of its
/// ValueType ([`GenericBound::bound_leaf`]), a named Table of that parameter.
fn bound_to(declared: &SlotType, bound: GenericBound, binding: ValueType) -> Result<SlotType> {
    match declared {
        SlotType::Leaf(leaf) => Ok(SlotType::Leaf(bound.bound_leaf(leaf, binding)?)),
        SlotType::Bundle { bundle, optional } => {
            let named = bundle.name().with_internal_context(|| {
                format!("a {declared}, of no named Table, names a generic parameter")
            })?;
            Ok(named
                .with_parameter(binding)
                .slot_type()?
                .optional_if(*optional))
        }
    }
}

impl InputSlotContract {
    /// Its type at a placement binding it `bound_types`: its declared one, unless it is generic,
    /// or its leaf's in the dimension bound.
    pub fn bound_type(&self, bound_types: &BoundTypes) -> Result<SlotType> {
        match self.bound_type_if_bound(bound_types) {
            Some(bound) => Ok(bound),
            None => bound_types.require(&self.id).cloned(),
        }
    }

    /// The encoding its code reads values in at a placement binding `bound_types`
    /// ([`bound_code_encoding`]). `None` for data.
    pub fn bound_code_encoding(&self, bound_types: &BoundTypes) -> Result<Option<CodeEncoding>> {
        let declared = (self.leaf_in(bound_types.dimension())).and_then(|leaf| leaf.code_encoding);
        bound_code_encoding(declared, self.parameter(), bound_types)
    }

    /// [`Self::bound_type`]; `None` for a generic one `bound_types` does not bind yet.
    pub fn bound_type_if_bound(&self, bound_types: &BoundTypes) -> Option<SlotType> {
        if self.is_generic() {
            return bound_types.type_of(&self.id).cloned();
        }
        Some(match self.leaf_in(bound_types.dimension()) {
            Some(leaf) => SlotType::Leaf(leaf.slot_type.clone()),
            None => self.slot_type(),
        })
    }

    /// The type a value set on it is held in ([`Self::held_leaf`]'s): its 3D form for one
    /// following the dimension, which a flip of dimension loses nothing of.
    pub fn held_value_type(&self) -> SlotType {
        (self.held_leaf()).map_or_else(
            || self.slot_type(),
            |leaf| SlotType::Leaf(leaf.slot_type.clone()),
        )
    }

    /// `held`, a value set on it or its default ([`Self::held_value_type`]), as a placement
    /// binding it `bound_types` reads it: projected from its 3D form into the dimension bound for
    /// one following the dimension (`Value::as_family_member`); a number held on a generic one,
    /// set while nothing bound it, each component of what it is bound to (`Value::splat`); `None`
    /// where it reads it as held.
    pub fn value_in_bound_dimension(
        &self,
        held: &Value,
        bound_types: &BoundTypes,
    ) -> Result<Option<Value>> {
        if self.is_generic()
            && held.value_type().is_scalar_number()
            && let Some(bound) = bound_types.type_of(&self.id).and_then(SlotType::as_leaf)
            && *bound.value_type() != held.value_type()
            && let Some([number]) = held.float_components()
        {
            return Ok(Value::splat(*bound.value_type(), *number));
        }
        let Some(leaf) = self.leaf_in(bound_types.dimension()) else {
            return Ok(None);
        };
        let bound = *leaf.slot_type.value_type();
        if held.value_type() == bound {
            return Ok(None);
        }
        held.as_family_member(bound).map(Some)
    }

    /// The value it holds once `edited`, a value as a placement reads it
    /// ([`Self::value_in_bound_dimension`]), replaces `held`: `held` with what `edited` sets of
    /// it, so a flip of dimension loses nothing of it (its z in 2D); `edited` where it is of the
    /// type held, or where `held` is a number on a generic one, read splatted.
    pub fn held_after_edit(&self, held: &Value, edited: Value) -> Result<Value> {
        if edited.value_type() == held.value_type()
            || (self.is_generic() && held.value_type().is_scalar_number())
        {
            return Ok(edited);
        }
        held.with_family_member_set(&edited)
    }

    /// `leaf_accepts` at a placement binding it `bound_types`: a generic
    /// Bundle's declared parts at the paths of the parts standing for them
    /// in the type it is bound to, which may find a member by its role under
    /// another id - its other parts are listed nowhere: they take what
    /// arrives; "any colour" what it declares, for the colour ValueType it is
    /// bound to (`ColorAccepts::of_value_type`); a leaf of code naming a generic parameter the
    /// encoding the parameter is bound to (`BoundTypes::parameter_encoding`); a named Table naming
    /// one what each of its columns declares.
    pub fn bound_leaf_accepts(&self, bound_types: &BoundTypes) -> Result<Vec<LeafAcceptance>> {
        let leaf = self.leaf_in(bound_types.dimension());
        if !self.is_generic() {
            return Ok(match leaf {
                Some(leaf) => vec![(
                    MemberPath::root(),
                    leaf.encodings.clone(),
                    leaf.storage.clone(),
                )],
                None => self.leaf_accepts(),
            });
        }
        let bound = self.bound_type(bound_types)?;
        if let Some(generic) = self.parameter()
            && let Some(encoding) = bound_types.parameter_encoding(&generic.name)
        {
            return match &bound {
                SlotType::Leaf(_) => Ok(vec![(
                    MemberPath::root(),
                    AcceptedEncodings::only(encoding),
                    None,
                )]),
                SlotType::Bundle { .. } => Ok(self.leaf_accepts()),
            };
        }
        if let Some(leaf) = leaf {
            let (AcceptedEncodings::Color(colors), Some(bound)) =
                (&leaf.encodings, bound.as_leaf())
            else {
                return Err(internal_error!(
                    "`{}`, any colour, accepts no colours part by part, or is bound to a {bound}",
                    self.id
                ));
            };
            return Ok(vec![(
                MemberPath::root(),
                AcceptedEncodings::Color(colors.of_value_type(bound.value_type())),
                leaf.storage.clone(),
            )]);
        }
        let matched = bound
            .matched_leaf_paths(&self.slot_type())
            .with_internal_context(|| {
                format!(
                    "`{}` is bound to a {bound}, which lacks its members",
                    self.id
                )
            })?;
        Ok((self.leaf_accepts().into_iter())
            .zip(matched)
            .map(|((_, accepts, format), leaf)| (leaf.produced, accepts, format))
            .collect())
    }
}

impl OutputSlotContract {
    /// Its type at a placement binding its scene's inputs `bound_types`: what a
    /// generic input received is that input's bound type, and a leaf declared
    /// of a generic parameter is of what that parameter is bound to.
    pub fn bound_type(&self, bound_types: &BoundTypes) -> Result<SlotType> {
        match &self.content {
            OutputContent::SameAs(same_as) => bound_types.require(&same_as.input).cloned(),
            OutputContent::ColumnsAdded(columns_added) => bound_types
                .require(&columns_added.base.input)?
                .with_columns_of(bound_types.require(&columns_added.columns_from.input)?),
            OutputContent::Leaf(leaves) => {
                let declared = &leaves.get(bound_types.dimension()).slot_type;
                Ok(SlotType::Leaf(match self.bound_parameter(bound_types)? {
                    Some((generic, binding)) => generic.bound.bound_leaf(declared, binding)?,
                    None => declared.clone(),
                }))
            }
            OutputContent::Bundle(_) => Ok(self.slot_type()),
        }
    }

    /// The encoding its code computes it in at a placement binding `bound_types`
    /// ([`bound_code_encoding`]). `None` for data.
    pub fn bound_code_encoding(&self, bound_types: &BoundTypes) -> Result<Option<CodeEncoding>> {
        let declared = (self.leaf_in(bound_types.dimension())).and_then(|leaf| leaf.code_encoding);
        bound_code_encoding(declared, self.generic.as_ref(), bound_types)
    }

    /// Its generic parameter and what `bound_types` binds it to; `None` for an output naming none.
    fn bound_parameter(&self, bound_types: &BoundTypes) -> Result<Option<(&Generic, ValueType)>> {
        let Some(generic) = &self.generic else {
            return Ok(None);
        };
        let binding = (bound_types.parameter(&generic.name))
            .with_internal_context(|| format!("`{}` is not bound", generic.name))?;
        Ok(Some((generic, binding)))
    }

    /// `leaf_produces` at a placement binding its scene's inputs `bound_types`:
    /// what a generic input received produces each part of its bound type
    /// as that input received it.
    pub fn bound_leaf_produces(&self, bound_types: &BoundTypes) -> Result<Vec<LeafProduction>> {
        match &self.content {
            OutputContent::SameAs(same_as) => Ok(same_as_produces(
                &self.bound_type(bound_types)?,
                &same_as.input,
            )),
            OutputContent::ColumnsAdded(columns_added) => Ok(columns_added_produces(
                &self.bound_type(bound_types)?,
                bound_types.require(&columns_added.columns_from.input)?,
                &columns_added.base.input,
                &columns_added.columns_from.input,
            )),
            OutputContent::Leaf(leaves) => {
                let leaf = leaves.get(bound_types.dimension());
                let encoding = match self.bound_code_encoding(bound_types)? {
                    Some(CodeEncoding::Fixed(encoding)) => {
                        ProducedEncoding::Fixed(Held::Value(encoding))
                    }
                    Some(CodeEncoding::ColorSpaceAtRuntime { .. }) | None => leaf.encoding.clone(),
                };
                Ok(vec![(MemberPath::root(), encoding)])
            }
            OutputContent::Bundle(_) => Ok(self.leaf_produces()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::{NumberValue, Vector2Value};
    use crate::{
        AcceptedRange, AlphaEncoding, AlphaRemoval, AngleUnit, BundleContract, ColorAccepts,
        ColorParts, ColorSpaceId, DeclaredInput, ElementRole, Encoding, InputSlot, LeafType,
        Member, OutputSlot, Part, RadianceParts, RadianceToColor, RadianceUnit, Role, Signature,
        Table, ValueType,
    };

    fn id(text: &str) -> SlotId {
        SlotId::new(text).unwrap()
    }

    fn generic(bound: GenericBound) -> Generic {
        Generic::new(t(), bound)
    }

    fn t() -> GenericName {
        GenericName::new("T").unwrap()
    }

    fn any_colour() -> Generic {
        generic(GenericBound::ColorOrRadiance)
    }

    /// A Mix's interface: `a` and `b` of one Interpolable `T`, the result a `T`.
    fn mixes() -> Interface {
        let of_t = |name: &str| {
            InputSlotContract::read_by_code(
                id(name),
                LeafType::single(ValueType::Number),
                Encoding::Number,
            )
            .generic_over(generic(GenericBound::Interpolable))
        };
        let mixed = OutputSlotContract::computed_by_code(
            id("mixed"),
            LeafType::single(ValueType::Number),
            Encoding::Number,
        )
        .generic_over(generic(GenericBound::Interpolable));
        Interface {
            inputs: vec![InputSlot::new(of_t("a")), InputSlot::new(of_t("b"))],
            outputs: vec![OutputSlot::new(mixed)],
        }
    }

    fn wired(a: Option<ValueType>, b: Option<ValueType>) -> impl Fn(&SlotId) -> Option<Arriving> {
        move |slot: &SlotId| {
            let value_type = if slot.as_str() == "a" { a } else { b };
            value_type.map(|value_type| Arriving::encoding_unknown(SlotType::single(value_type)))
        }
    }

    #[test]
    fn a_parameter_is_bound_by_the_inputs_naming_it() {
        let interface = mixes();
        let angles =
            (interface.bind(None, wired(Some(ValueType::Angle), Some(ValueType::Angle)))).unwrap();
        assert_eq!(angles.parameter(&t()), Some(ValueType::Angle));
        assert_eq!(
            interface.outputs[0].contract.bound_type(&angles).unwrap(),
            SlotType::single(ValueType::Angle)
        );
        let one_wired = interface
            .bind(None, wired(None, Some(ValueType::Length)))
            .unwrap();
        assert_eq!(one_wired.parameter(&t()), Some(ValueType::Length));
        let none_wired = interface.bind(None, wired(None, None)).unwrap();
        assert_eq!(none_wired.parameter(&t()), Some(ValueType::Number));
    }

    /// Multiply's `b`, holding a number set while nothing bound it, multiplies each component of
    /// the vector wired into `a` by it.
    #[test]
    fn a_number_held_on_a_generic_input_splats_into_the_vector_it_is_bound_to() {
        let of_t = |name: &str| {
            InputSlotContract::read_by_code(
                id(name),
                LeafType::single(ValueType::Number),
                Encoding::Number,
            )
            .generic_over(generic(GenericBound::Arithmetic))
        };
        let interface = Interface {
            inputs: vec![InputSlot::new(of_t("a")), InputSlot::new(of_t("b"))],
            outputs: Vec::new(),
        };
        let bound = (interface.bind(None, wired(Some(ValueType::Vector2), None))).unwrap();
        let held = Value::Number(NumberValue(2.0));
        assert_eq!(
            (interface.inputs[1].contract)
                .value_in_bound_dimension(&held, &bound)
                .unwrap(),
            Some(Value::Vector2(Vector2Value(glam::DVec2::splat(2.0))))
        );
        let edited = Value::Vector2(Vector2Value(glam::DVec2::new(2.0, 3.0)));
        assert_eq!(
            (interface.inputs[1].contract)
                .held_after_edit(&held, edited.clone())
                .unwrap(),
            edited
        );
    }

    #[test]
    fn a_parameter_wired_two_types_is_refused() {
        let interface = mixes();
        let disagreeing = wired(Some(ValueType::Angle), Some(ValueType::Length));
        assert!(interface.bind(None, disagreeing).is_err());
    }

    /// A colour mixes in a space chosen for it: Mix Colors', never the generic Mix's.
    #[test]
    fn interpolable_refuses_a_colour_and_a_radiance() {
        for colour in [ValueType::Color, ValueType::Radiance] {
            assert!(mixes().bind(None, wired(Some(colour), None)).is_err());
        }
    }

    /// Every slot of `T` shares one encoding: the one arriving into the first wired, `b`
    /// converted into it, the output produced in it - each arriving as its producer computes it
    /// (`OutputSlotContract::arriving_encoding`), as the editor's placement and the compile's both
    /// read it.
    #[test]
    fn a_parameter_shares_the_encoding_arriving_into_its_first_wired_slot() {
        let interface = mixes();
        let unit = |unit| Encoding::Angle { unit };
        let degrees = unit(AngleUnit::Degrees);
        let output = |name: &str, encoding: Encoding| {
            OutputSlot::new(OutputSlotContract::computed_by_code(
                id(name),
                LeafType::single(ValueType::Angle),
                encoding,
            ))
        };
        let producers = Interface {
            inputs: Vec::new(),
            outputs: vec![
                output("in_degrees", degrees),
                output("in_radians", unit(AngleUnit::Radians)),
            ],
        };
        let bound = interface
            .bind(None, |slot| {
                let producer = &producers.outputs[usize::from(slot.as_str() != "a")].contract;
                Some(Arriving {
                    slot_type: SlotType::single(ValueType::Angle),
                    encoding: (producers.arriving_encoding(producer, &BoundTypes::default()))
                        .unwrap(),
                    conversion: None,
                })
            })
            .unwrap();
        assert_eq!(bound.parameter_encoding(&t()), Some(degrees));
        let [(_, b_accepts, _)] = &interface.inputs[1]
            .contract
            .bound_leaf_accepts(&bound)
            .unwrap()[..]
        else {
            panic!("a leaf input has one leaf");
        };
        assert_eq!(*b_accepts, AcceptedEncodings::only(degrees));
        assert_eq!(
            interface.outputs[0]
                .contract
                .bound_leaf_produces(&bound)
                .unwrap(),
            [(
                MemberPath::root(),
                ProducedEncoding::Fixed(Held::Value(degrees))
            )]
        );
        // Nothing of a known encoding wired: the one a value set on `a` is stored in.
        let unknown = interface
            .bind(None, wired(None, Some(ValueType::Angle)))
            .unwrap();
        assert_eq!(
            unknown.parameter_encoding(&t()),
            Some(unit(AngleUnit::Radians))
        );
    }

    /// An opacity mixes, as the number it is, along a straight line.
    #[test]
    fn interpolable_takes_an_opacity() {
        let opacities = wired(Some(ValueType::Opacity), None);
        let bound = mixes().bind(None, opacities).unwrap();
        assert_eq!(bound.parameter(&t()), Some(ValueType::Opacity));
    }

    #[test]
    fn interpolable_refuses_text() {
        let interface = mixes();
        let text = wired(Some(ValueType::Text), None);
        assert!(interface.bind(None, text).is_err());
    }

    /// A Time Point binds no Interpolable: it is converted into what the other wire binds, or
    /// alone into a Number, and refused where nothing converts it into the binding.
    #[test]
    fn a_wire_its_bound_admits_not_is_converted_into_the_binding() {
        let interface = mixes();
        let binding = |a, b| (interface.bind(None, wired(a, b))).map(|bound| bound.parameter(&t()));
        let time = Some(ValueType::TimePoint);
        assert_eq!(
            binding(Some(ValueType::Number), time).unwrap(),
            Some(ValueType::Number)
        );
        assert_eq!(binding(time, None).unwrap(), Some(ValueType::Number));
        assert_eq!(
            binding(time, Some(ValueType::Length)).unwrap(),
            Some(ValueType::Length)
        );
        assert!(binding(time, Some(ValueType::Position2D)).is_err());
    }

    fn column(name: &str, value_type: ValueType, role: Option<Role>) -> InputSlotContract {
        let contract = InputSlotContract::new(
            id(name),
            LeafType::list(value_type),
            AcceptedEncodings::only(Encoding::Vector2),
        );
        match role {
            Some(role) => contract.with_role(role),
            None => contract,
        }
    }

    /// A Sort's interface: any Table that has a position, and the same
    /// Table out.
    fn sorts_positions() -> Interface {
        let positions = BundleContract::new(
            vec![column(
                "position",
                ValueType::Vector2,
                Some(Role::Element(ElementRole::Position)),
            )],
            true,
        )
        .unwrap();
        let table = InputSlotContract::bundle(id("table"), positions).generic();
        let sorted = OutputSlotContract::same_as(id("sorted"), &table);
        Interface {
            inputs: vec![InputSlot::new(table)],
            outputs: vec![OutputSlot::new(sorted)],
        }
    }

    fn points_table(position_id: &str) -> SlotType {
        let member = |name: &str, value_type: ValueType, role: Option<Role>| Member {
            id: id(name),
            slot_type: SlotType::column_of(value_type),
            role,
        };
        SlotType::bundle(
            Table::new(
                vec![
                    member("size", ValueType::Number, None),
                    member(
                        position_id,
                        ValueType::Vector2,
                        Some(Role::Element(ElementRole::Position)),
                    ),
                ],
                vec![],
            )
            .unwrap(),
        )
    }

    #[test]
    fn a_generic_interface_verifies() {
        sorts_positions().signature().verify().unwrap();
    }

    /// The output is the whole Table wired in, its extra columns included;
    /// what it declares still accepts what it lists, at the path of the
    /// member standing for it.
    #[test]
    fn an_output_the_same_as_a_generic_input_is_its_bound_type() {
        let interface = sorts_positions();
        let wired = points_table("where");
        let bound_types = interface
            .bind(None, |_| Some(Arriving::encoding_unknown(wired.clone())))
            .unwrap();
        let output = &interface.outputs[0].contract;
        assert_eq!(output.bound_type(&bound_types).unwrap(), wired);
        let accepts = interface.inputs[0]
            .contract
            .bound_leaf_accepts(&bound_types)
            .unwrap();
        let paths: Vec<_> = accepts.iter().map(|(path, _, _)| path.clone()).collect();
        assert_eq!(paths, [MemberPath::root().then(&id("where"))]);
        let produces = output.bound_leaf_produces(&bound_types).unwrap();
        assert_eq!(produces.len(), wired.leaves().len());
        assert!(
            produces
                .iter()
                .all(|(_, produces)| *produces == ProducedEncoding::SameAs(id("table")))
        );
    }

    /// Add columns' interface: any Table, any other Table, the second's
    /// columns added to the first.
    fn adds_columns() -> Interface {
        let any_table = || BundleContract::<InputSlotContract>::new(vec![], true).unwrap();
        let table = InputSlotContract::bundle(id("table"), any_table()).generic();
        let added = InputSlotContract::bundle(id("added"), any_table()).generic();
        let merged = OutputSlotContract::columns_added(id("merged"), &table, &added).unwrap();
        Interface {
            inputs: vec![InputSlot::new(table), InputSlot::new(added)],
            outputs: vec![OutputSlot::new(merged)],
        }
    }

    fn table_of(columns: &[(&str, ValueType)]) -> SlotType {
        let columns = columns
            .iter()
            .map(|(name, value_type)| Member {
                id: id(name),
                slot_type: SlotType::column_of(*value_type),
                role: None,
            })
            .collect();
        SlotType::bundle(Table::new(columns, vec![]).unwrap())
    }

    /// The second Table's column of an id the first has replaces it where
    /// it is, in its own type; its others come after; each part is
    /// produced as the input it comes from received it.
    #[test]
    fn an_output_adding_columns_is_both_bound_types_merged() {
        let interface = adds_columns();
        interface.signature().verify().unwrap();
        let bound_types = interface
            .bind(None, |input| {
                Some(Arriving::encoding_unknown(match input.as_str() {
                    "table" => table_of(&[("x", ValueType::Number), ("word", ValueType::Text)]),
                    _ => table_of(&[("size", ValueType::Number), ("x", ValueType::Integer)]),
                }))
            })
            .unwrap();
        let output = &interface.outputs[0].contract;
        assert_eq!(
            output.bound_type(&bound_types).unwrap(),
            table_of(&[
                ("x", ValueType::Integer),
                ("word", ValueType::Text),
                ("size", ValueType::Number)
            ])
        );
        let from: Vec<String> = output
            .bound_leaf_produces(&bound_types)
            .unwrap()
            .into_iter()
            .map(|(_, produces)| match produces {
                ProducedEncoding::SameAs(input) => input.to_string(),
                other => panic!("an added column is produced as {other:?}"),
            })
            .collect();
        assert_eq!(from, ["added", "table", "added"]);
    }

    #[test]
    fn columns_are_added_only_from_a_table_to_a_table() {
        let column = SlotType::column_of(ValueType::Number);
        let table = table_of(&[("x", ValueType::Number)]);
        assert!(table.with_columns_of(&column).is_err());
        assert!(column.with_columns_of(&table).is_err());
    }

    #[test]
    fn a_generic_input_refuses_what_its_bound_refuses() {
        let interface = sorts_positions();
        assert!(interface.bind(None, |_| None).is_err());
        let no_position = SlotType::bundle(
            Table::new(
                vec![Member {
                    id: id("size"),
                    slot_type: SlotType::column_of(ValueType::Number),
                    role: None,
                }],
                vec![],
            )
            .unwrap(),
        );
        assert!(
            interface
                .bind(None, |_| Some(Arriving::encoding_unknown(
                    no_position.clone()
                )))
                .is_err()
        );
    }

    /// What a blur reads: a `Color` in sRGB, an overshoot kept, or `Radiance`.
    fn srgb_or_radiance() -> AcceptedEncodings {
        AcceptedEncodings::Color(ColorAccepts {
            color: Some(ColorParts {
                spaces: Part::List(vec![ColorSpaceId::Srgb]),
                alphas: Part::List(vec![AlphaEncoding::Straight]),
                range: AcceptedRange::Overshoot,
            }),
            radiance: Some(RadianceParts {
                alphas: Part::List(vec![AlphaEncoding::Straight]),
            }),
            alpha_removal: AlphaRemoval::default(),
            radiance_to_color: RadianceToColor::default(),
        })
    }

    /// A blur's interface: an image of any colour, and the same out.
    fn blurs() -> Interface {
        let image =
            InputSlotContract::new(id("image"), LeafType::RADIANCE_IMAGE, srgb_or_radiance())
                .generic_over(any_colour());
        let blurred = OutputSlotContract::same_as(id("blurred"), &image);
        Interface {
            inputs: vec![InputSlot::new(image)],
            outputs: vec![OutputSlot::new(blurred)],
        }
    }

    #[test]
    fn a_generic_image_of_any_colour_verifies() {
        blurs().signature().verify().unwrap();
    }

    /// `Radiance` stays `Radiance`; a `Color`, a grey and nothing wired (a
    /// black image plugs it) bind a `Color`; the input keeps the
    /// form and alpha it declares.
    #[test]
    fn a_generic_colour_input_binds_the_colour_kind_wired_into_it() {
        let interface = blurs();
        let bound_value_type = |wired: Option<SlotType>| {
            let bound_types = interface
                .bind(None, |_| wired.clone().map(Arriving::encoding_unknown))
                .unwrap();
            let output = interface.outputs[0].contract.bound_type(&bound_types);
            let bound = output.unwrap();
            assert!(bound.as_leaf().unwrap().is_function_of_a_position_2d());
            assert!(bound.as_leaf().unwrap().wrappers().with_alpha);
            *bound.as_leaf().unwrap().value_type()
        };
        let image = |value_type| {
            Some(SlotType::Leaf(LeafType::function_of_a_position_2d(
                value_type,
            )))
        };
        assert_eq!(
            bound_value_type(image(ValueType::Radiance)),
            ValueType::Radiance
        );
        assert_eq!(bound_value_type(image(ValueType::Color)), ValueType::Color);
        assert_eq!(
            bound_value_type(Some(SlotType::single(ValueType::Number))),
            ValueType::Color
        );
        assert_eq!(bound_value_type(None), ValueType::Color);
        // A shape is drawn, as a colour; a single distance read as the grey of its distance.
        assert_eq!(
            bound_value_type(image(ValueType::SignedDistance)),
            ValueType::Color
        );
        assert_eq!(
            bound_value_type(Some(SlotType::single(ValueType::SignedDistance))),
            ValueType::Color
        );
        assert!(
            interface
                .bind(None, |_| image(ValueType::Text)
                    .map(Arriving::encoding_unknown))
                .is_err()
        );
    }

    /// An output of an input's colour ValueType takes that ValueType, keeping its own
    /// alpha, and its encoding from its data rather than from the input.
    #[test]
    fn an_output_of_a_generic_input_s_colour_kind_takes_its_kind_alone() {
        let mut interface = blurs();
        let input = interface.inputs[0].contract.clone();
        interface.outputs = vec![OutputSlot::new(OutputSlotContract::value_type_of(
            id("shown"),
            &input,
            LeafType::function_of_a_position_2d(ValueType::Radiance),
        ))];
        interface.signature().verify().unwrap();
        let output = &interface.outputs[0].contract;
        for value_type in [ValueType::Color, ValueType::Radiance] {
            let bound_types = interface
                .bind(None, |_| {
                    Some(Arriving::encoding_unknown(SlotType::Leaf(
                        LeafType::function_of_a_position_2d(value_type).with_alpha(),
                    )))
                })
                .unwrap();
            assert_eq!(
                output.bound_type(&bound_types).unwrap(),
                SlotType::Leaf(LeafType::function_of_a_position_2d(value_type))
            );
            assert_eq!(
                output.bound_leaf_produces(&bound_types).unwrap(),
                [(MemberPath::root(), ProducedEncoding::AtRuntime)]
            );
        }
        let not_generic = InputSlotContract {
            generic: None,
            ..input
        };
        interface.inputs[0] = InputSlot::new(not_generic);
        assert!(interface.signature().verify().is_err());
    }

    /// Bound to a `Color`, it accepts what it declares of a `Color`; bound to
    /// `Radiance`, what it declares of `Radiance`.
    #[test]
    fn a_generic_colour_input_accepts_its_bound_kind() {
        let interface = blurs();
        let input = &interface.inputs[0].contract;
        let accepts_when_bound_to = |value_type| {
            let bound_types = interface
                .bind(None, |_| {
                    Some(Arriving::encoding_unknown(SlotType::Leaf(
                        LeafType::function_of_a_position_2d(value_type),
                    )))
                })
                .unwrap();
            let [(path, accepts, _)] = &input.bound_leaf_accepts(&bound_types).unwrap()[..] else {
                panic!("a leaf input has one leaf");
            };
            assert!(path.is_root());
            accepts.listed(&value_type).unwrap().into_owned()
        };
        assert_eq!(
            accepts_when_bound_to(ValueType::Color),
            srgb_or_radiance()
                .listed(&ValueType::Color)
                .unwrap()
                .into_owned()
        );
        let light = accepts_when_bound_to(ValueType::Radiance);
        assert_eq!(light.len(), 1, "straight: {light:?}");
        assert!(light.iter().all(|encoding| {
            matches!(encoding, Encoding::Radiance { .. }) && !encoding.is_in_range()
        }));
    }

    /// A generic leaf input is "any colour", single or an image, accepting
    /// either ValueType.
    #[test]
    fn a_generic_leaf_input_is_any_colour() {
        let verifies = |slot_type: LeafType, accepts: AcceptedEncodings| {
            Signature {
                inputs: vec![
                    InputSlotContract::new(id("x"), slot_type, accepts).generic_over(any_colour()),
                ],
                outputs: Vec::new(),
            }
            .verify()
            .is_ok()
        };
        assert!(verifies(
            LeafType::single(ValueType::Radiance).with_alpha(),
            srgb_or_radiance()
        ));
        assert!(!verifies(
            LeafType::single(ValueType::Number),
            AcceptedEncodings::only(Encoding::Number),
        ));
        assert!(
            !verifies(LeafType::IMAGE, srgb_or_radiance()),
            "a Color binds only itself"
        );
        assert!(!verifies(
            LeafType::list(ValueType::Radiance).with_alpha(),
            srgb_or_radiance()
        ));
        assert!(
            !verifies(
                LeafType::RADIANCE_IMAGE,
                AcceptedEncodings::only(Encoding::Radiance {
                    unit: RadianceUnit::Relative,
                    alpha: AlphaEncoding::Straight,
                })
            ),
            "accepted part by part, to be built for either kind"
        );
        let no_radiance = AcceptedEncodings::Color(ColorAccepts {
            radiance: None,
            ..match srgb_or_radiance() {
                AcceptedEncodings::Color(colors) => colors,
                AcceptedEncodings::Any | AcceptedEncodings::List(_) => unreachable!(),
            }
        });
        assert!(
            !verifies(LeafType::RADIANCE_IMAGE, no_radiance),
            "it may be bound to `Radiance`"
        );
    }

    /// Only a whole Bundle input, or "any colour", is generic, and only a
    /// Bundle may be a Table of no column.
    #[test]
    fn a_generic_input_is_a_bundle() {
        let any_table = BundleContract::<InputSlotContract>::new(vec![], true).unwrap();
        let not_generic = Signature {
            inputs: vec![InputSlotContract::bundle(id("table"), any_table.clone())],
            outputs: Vec::new(),
        };
        assert!(not_generic.verify().is_err());
        let generic = Signature {
            inputs: vec![InputSlotContract::bundle(id("table"), any_table).generic()],
            outputs: Vec::new(),
        };
        generic.verify().unwrap();
    }

    /// A Brick taking a position and an offset, generic over its dimension.
    fn translates() -> Interface {
        let declared: Vec<DeclaredInput> = serde_json::from_str(
            r#"[{"id": "p", "type": "Position"}, {"id": "offset", "type": "Displacement"}]"#,
        )
        .unwrap();
        Interface {
            inputs: crate::declared_input_slots(&declared, Carrier::Data, &|_, _| Ok(None))
                .unwrap(),
            outputs: Vec::new(),
        }
    }

    #[test]
    fn a_scene_following_the_dimension_is_bound_to_what_is_wired_into_it() {
        let interface = translates();
        let in_three = SlotType::single(ValueType::Position3D);
        let bound = interface
            .bind(None, |input| {
                (input.as_str() == "p").then(|| Arriving::encoding_unknown(in_three.clone()))
            })
            .unwrap();
        assert_eq!(bound.dimension(), Dimension::Three);
        let offset = &interface.inputs[1].contract;
        assert_eq!(
            offset.bound_type(&bound).unwrap(),
            SlotType::single(ValueType::Displacement3D)
        );
        let unwired = interface.bind(None, |_| None).unwrap();
        assert_eq!(unwired.dimension(), Dimension::default());
        assert_eq!(
            offset.bound_type(&unwired).unwrap(),
            SlotType::single(ValueType::Displacement2D)
        );
    }

    #[test]
    fn two_inputs_wired_values_of_two_dimensions_are_refused() {
        let interface = translates();
        let wired = |input: &SlotId| match input.as_str() {
            "p" => Some(SlotType::single(ValueType::Position2D)),
            _ => Some(SlotType::single(ValueType::Vector3)),
        };
        let error = interface
            .bind(None, |input| wired(input).map(Arriving::encoding_unknown))
            .unwrap_err()
            .to_string();
        assert!(error.contains("'p'") && error.contains("'offset'"));
    }
}
