//! An input as a file declares it, by hand: one object of an ordered array, keyed by its `id`.

use crate::prelude::{EnumOption, EnumValue, Value};
use crate::{
    Accepts, AlphaEncoding, AngleUnit, ByDimension, Carrier, ColorRange, ColorSpace, ColorStorage,
    Condition, CoordinateSpace, DeclaredType, Dimension, DirectionStorage, Domain, EditingSpec,
    Encoding, FloatWidth, Form, GenericName, InputPart, InputSlot, InputSlotContract, IntWidth,
    Interface, LeafInput, LeafType, OptionId, Role, SlotId, SlotType, TimeEncoding, ValueType,
    ValueTypeFamily,
};
use crate::{DefaultFunction, NamedTable, TableRows};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::collections::BTreeMap;
use utils::{OptionExt, Result, ResultExt, unsupported_error, user_error};

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeclaredInput {
    pub id: SlotId,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(rename = "type")]
    pub declared_type: DeclaredType,
    /// The archetype part it plays.
    #[serde(default)]
    pub role: Option<InputPart>,
    /// What it starts at, as written ([`DeclaredInput::default`]).
    #[serde(default, rename = "default")]
    pub written_default: Option<serde_json::Value>,
    /// The value at which it leaves what it acts on unchanged, written as a value `default` is
    /// (`InputSlot::identity`).
    #[serde(default)]
    pub identity: Option<serde_json::Value>,
    #[serde(default)]
    pub domain: Option<Domain>,
    /// An Enum's options, as the slot's contract lists them.
    #[serde(default)]
    pub options: Vec<OptionId>,
    /// Refused on an Enum, whose editing is always the dropdown of its options.
    #[serde(default)]
    pub editing: EditingSpec,
    /// When it is used, read from another input's value; always when absent, unless the file
    /// kind derives it.
    #[serde(default)]
    pub used_when: Option<Condition>,
    /// The space its code reads a colour or a 3D direction in ([`DeclaredEncoding`]).
    #[serde(default)]
    pub space: Option<DeclaredSpace>,
    /// The alpha its code reads a colour with alpha in.
    #[serde(default)]
    pub alpha: Option<AlphaEncoding>,
    /// The unit its code reads an angle or a 2D rotation in.
    #[serde(default)]
    pub unit: Option<AngleUnit>,
}

/// What an input declares it starts at ([`DeclaredInput::default`]).
#[derive(Clone, Debug, PartialEq)]
pub enum DeclaredDefault<'a> {
    /// Its ValueType's default, an Enum's first option.
    None,
    /// A value as its ValueType holds it, without the ValueType around it (`9.81` for a Number,
    /// `[0, 1]` for a Vector2, an option's id for an Enum). A ValueType named without its
    /// dimension takes a 2D or a 3D value, which each dimension reads as its own.
    Value(&'a serde_json::Value),
    /// The entry a function input, or a role input, places while nothing is wired into it,
    /// written with its package (`"coollab::Disk"`), and what it sets of that function's unwired
    /// inputs (`{function: "coollab::Keyframes", inputs: {keys: [..]}}`).
    Function(DefaultFunction),
}

/// A default function as a file writes it whole: `{function: "coollab::Keyframes", inputs: {..}}`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WrittenDefaultFunction {
    function: String,
    #[serde(default)]
    inputs: BTreeMap<SlotId, serde_json::Value>,
}

/// A space a file declares its code reads a value in: a colour's, or a 3D direction's frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DeclaredSpace {
    Color(ColorSpace),
    Coordinate(CoordinateSpace),
}

/// The parts of an encoding beyond its width a file declares its code reads a value in: what a
/// WGSL type cannot say. Required for a ValueType whose encoding has that choice
/// (`ValueType::has_encoding_choice`), refused for any other.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeclaredEncoding {
    pub space: Option<DeclaredSpace>,
    pub alpha: Option<AlphaEncoding>,
    pub unit: Option<AngleUnit>,
}

impl DeclaredEncoding {
    pub const fn new(
        space: Option<DeclaredSpace>,
        alpha: Option<AlphaEncoding>,
        unit: Option<AngleUnit>,
    ) -> Self {
        Self { space, alpha, unit }
    }

    /// What a slot declares to read a `value_type` as a shader works on it
    /// (`working_shader_encoding`, which a test keeps it in step with): a colour in linear light,
    /// its alpha premultiplied; an angle and a 2D rotation in radians; a 3D direction in the
    /// scene's frame. Nothing for a ValueType of no choice.
    pub fn working(value_type: ValueType) -> Self {
        let none = Self::default();
        match value_type {
            ValueType::Color => Self {
                space: Some(DeclaredSpace::Color(ColorSpace::LinearSrgb)),
                alpha: Some(AlphaEncoding::Premultiplied),
                ..none
            },
            ValueType::Radiance => Self {
                alpha: Some(AlphaEncoding::Premultiplied),
                ..none
            },
            ValueType::Angle | ValueType::Rotation2D => Self {
                unit: Some(AngleUnit::Radians),
                ..none
            },
            ValueType::Direction3D => Self {
                space: Some(DeclaredSpace::Coordinate(CoordinateSpace::World)),
                ..none
            },
            // A ValueType of no choice, which declares nothing (`chosen_shader_encoding`).
            _ => none,
        }
    }

    /// The 32-bit encoding a shader reads a value of `slot_type` in, as declared: a colour in its
    /// `space` (overshooting), with its `alpha` when it has one; an angle or a 2D rotation in its
    /// `unit`; a 3D direction in its `space`; a time or a duration in seconds, its one encoding in
    /// a shader. `None` for a ValueType with no choice, which its WGSL type says. A user error
    /// naming the key missing, or one its ValueType has no use for.
    pub fn chosen_shader_encoding(&self, slot_type: &LeafType) -> Result<Option<Encoding>> {
        let value_type = *slot_type.value_type();
        let DeclaredEncoding { space, alpha, unit } = *self;
        let refuse = |key: &str, present: bool| -> Result<()> {
            if present {
                return Err(user_error!(
                    "it declares a `{key}`, which a {} has not",
                    value_type.label()
                )
                .fix(format!("remove `{key}`")));
            }
            Ok(())
        };
        Ok(Some(match value_type {
            ValueType::Color => {
                refuse("unit", unit.is_some())?;
                let Some(DeclaredSpace::Color(space)) = space else {
                    return Err(user_error!(
                        "it declares no colour `space`, the one its code reads the colour in"
                    )
                    .fix(r#"add `space: "LinearSrgb"` to read it in linear light, where colours blend and add up, or `space: "Srgb"` to read it as a picker shows it"#));
                };
                let alpha = match (slot_type.wrappers().with_alpha, alpha) {
                    (
                        true,
                        Some(alpha @ (AlphaEncoding::Straight | AlphaEncoding::Premultiplied)),
                    ) => alpha,
                    (true, Some(AlphaEncoding::Opaque) | None) => {
                        return Err(user_error!(
                            "it declares no `alpha`, the one its code reads the colour's in"
                        )
                        .fix(r#"add `alpha: "Straight"` to read the colour as it is, its alpha beside it, or `alpha: "Premultiplied"` to read it multiplied by its alpha"#));
                    }
                    (false, alpha) => {
                        refuse("alpha", alpha.is_some())?;
                        AlphaEncoding::Opaque
                    }
                };
                Encoding::Color {
                    storage: ColorStorage::float(FloatWidth::F32, ColorRange::Overshoot),
                    space,
                    alpha,
                }
            }
            ValueType::Angle | ValueType::Rotation2D => {
                refuse("space", space.is_some())?;
                refuse("alpha", alpha.is_some())?;
                let unit = unit.ok_or_else(|| {
                    user_error!("it declares no `unit`, the one its code reads the angle in").fix(
                        r#"add `unit: "Radians"`, what WGSL's `sin` and `cos` take, or `unit: "Degrees"`, or `unit: "Turns"`"#,
                    )
                })?;
                let width = FloatWidth::F32;
                match value_type {
                    ValueType::Angle => Encoding::Angle { width, unit },
                    _ => Encoding::Rotation2D { width, unit },
                }
            }
            ValueType::Direction3D => {
                refuse("alpha", alpha.is_some())?;
                refuse("unit", unit.is_some())?;
                let Some(DeclaredSpace::Coordinate(space)) = space else {
                    return Err(user_error!(
                        "it declares no `space`, the frame its code reads the direction in"
                    )
                    .fix(r#"add `space: "World"`, the scene's"#));
                };
                Encoding::Direction3D {
                    storage: DirectionStorage::Float(FloatWidth::F32),
                    space,
                }
            }
            // Seconds in a 32-bit float: a shader holds a time no other way.
            ValueType::TimePoint | ValueType::Duration => {
                refuse("space", space.is_some())?;
                refuse("alpha", alpha.is_some())?;
                refuse("unit", unit.is_some())?;
                let seconds = TimeEncoding::Seconds(FloatWidth::F32);
                match value_type {
                    ValueType::TimePoint => Encoding::TimePoint(seconds),
                    _ => Encoding::Duration(seconds),
                }
            }
            ValueType::Radiance => {
                return Err(unsupported_error!(
                    "a declared {} read by a shader",
                    value_type.label()
                ));
            }
            _ => {
                refuse("space", space.is_some())?;
                refuse("alpha", alpha.is_some())?;
                refuse("unit", unit.is_some())?;
                return Ok(None);
            }
        }))
    }

    /// The 32-bit encoding a shader reads a value of `slot_type` in: as declared where its
    /// ValueType has a choice ([`Self::chosen_shader_encoding`]), its ValueType's own otherwise
    /// (`Encoding::of_shader_value`).
    pub fn shader_encoding(&self, slot_type: &LeafType) -> Result<Encoding> {
        match self.chosen_shader_encoding(slot_type)? {
            Some(declared) => Ok(declared),
            // An option by its number (`EnumOption::as_int`), as an ISF's `long` reads it.
            None if *slot_type.value_type() == ValueType::Enum => {
                Ok(Encoding::Integer(IntWidth::I32))
            }
            None => {
                let value_type = *slot_type.value_type();
                Encoding::of_shader_value(value_type)
                    .ok_or_else(|| unsupported_error!("a {value_type:?} read by a shader"))
            }
        }
    }
}

/// The inputs `declared` declares, in order, verified as an interface's are (unique ids, options
/// only on an Enum, a domain within its ValueType's), their conditions aside: one may name an
/// input the file kind adds (a particle rule's `drive_color`), so the interface built of them
/// verifies those. One naming a ValueType without its dimension follows the dimension
/// (`InputSlotContract::follows_dimension`), which a placement binds - to what is wired into it in
/// a graph, to its system's in a particle scene - its default and identity held in their 3D form,
/// so a flip of dimension loses nothing of them; a user error where it would be refused in either
/// dimension (a `Direction` declaring no `space`, which a 3D one is read in). An input's default
/// function is the one it declares; `None` when it declares none, which the file kind may give.
pub fn declared_input_slots(declared: &[DeclaredInput]) -> Result<Vec<InputSlot>> {
    let inputs = declared
        .iter()
        .map(|input| {
            input
                .slot()
                .with_context(|| format!("in input `{}`", input.id))
        })
        .collect::<Result<Vec<_>>>()?;
    let unconditioned = (inputs.iter().cloned())
        .map(|mut input| {
            input.contract.used_when = None;
            input
        })
        .collect();
    Interface {
        inputs: unconditioned,
        outputs: Vec::new(),
        functions: Vec::new(),
    }
    .verify()?;
    Ok(inputs)
}

impl DeclaredInput {
    /// It, the generic parameter its type names bound to `binding_of` it ([`DeclaredType::bound`]).
    pub fn bound(&self, binding_of: impl Fn(&GenericName) -> Result<ValueType>) -> Result<Self> {
        let beside = DeclaredEncoding::new(self.space, self.alpha, self.unit);
        let (declared_type, encoding) = (self.declared_type)
            .bound(beside, binding_of)
            .with_context(|| format!("in input `{}`", self.id))?;
        Ok(Self {
            declared_type,
            space: encoding.space,
            alpha: encoding.alpha,
            unit: encoding.unit,
            ..self.clone()
        })
    }

    /// The 32-bit encoding its code reads it in, in `dimension`
    /// ([`DeclaredEncoding::shader_encoding`]).
    pub fn shader_encoding(&self, dimension: Dimension) -> Result<Encoding> {
        self.declared_encoding(dimension)?
            .shader_encoding(&self.slot_type(dimension)?)
    }

    /// Its type in `dimension`, a colour declaring an alpha having one.
    pub fn slot_type(&self, dimension: Dimension) -> Result<LeafType> {
        (self.declared_type).leaf_type(&self.declared_encoding(dimension)?, dimension)
    }

    /// What it starts at, its `default` told by its type: a function input's, and a role input's
    /// written as a string or an object `{function, inputs}`, names an entry - the second
    /// setting some of its unwired inputs. A user error for a function input's naming none.
    pub fn default(&self) -> Result<DeclaredDefault<'_>> {
        let Some(written) = &self.written_default else {
            return Ok(DeclaredDefault::None);
        };
        let is_function = matches!(self.declared_type, DeclaredType::Function(_));
        let names_a_function =
            is_function || (self.role.is_some() && (written.is_string() || written.is_object()));
        if !names_a_function {
            return Ok(DeclaredDefault::Value(written));
        }
        let fix = r#"name the function it places with its package, `default: "coollab::Disk"`, or `default: {function: "coollab::Keyframes", inputs: {keys: [..]}}` to set its inputs"#;
        let (reference, inputs) = match written {
            serde_json::Value::String(reference) => (reference.as_str(), BTreeMap::new()),
            serde_json::Value::Object(object) => {
                let written: WrittenDefaultFunction =
                    serde_json::from_value(serde_json::Value::Object(object.clone()))
                        .context("reading its default function")
                        .fix(fix)?;
                return Ok(DeclaredDefault::Function(DefaultFunction {
                    entry: (written.function.parse()).context("its default names no entry")?,
                    inputs: written.inputs,
                }));
            }
            _ => return Err(user_error!("its default names no entry").fix(fix)),
        };
        Ok(DeclaredDefault::Function(DefaultFunction {
            entry: reference.parse().context("its default names no entry")?,
            inputs,
        }))
    }

    /// What it declares of its encoding in `dimension`: beside its type for a single value,
    /// inside what a function returns for a function.
    fn declared_encoding(&self, dimension: Dimension) -> Result<DeclaredEncoding> {
        (self.declared_type).encoding(
            DeclaredEncoding::new(self.space, self.alpha, self.unit),
            dimension,
        )
    }

    fn slot(&self) -> Result<InputSlot> {
        let mut slot = match &self.declared_type {
            DeclaredType::Table(table) => self.table_slot(&table.named()?)?,
            DeclaredType::Value(_) | DeclaredType::Function(_) | DeclaredType::Generic(_) => {
                self.slot_without_role()?
            }
        };
        if let Some(part) = self.role {
            slot.contract = slot.contract.with_role(Role::Archetype(part.part()));
        }
        if let DeclaredDefault::Function(entry) = self.default()? {
            slot.default_function = Some(entry);
        }
        Ok(slot)
    }

    /// Its slot, a Table input taking a `named` Table, starting as the rows its default writes:
    /// no identity, domain, options nor editing, which only a value has.
    fn table_slot(&self, named: &NamedTable) -> Result<InputSlot> {
        if self.identity.is_some()
            || self.domain.is_some()
            || !self.options.is_empty()
            || !is_default_editing(&self.editing)
        {
            return Err(user_error!(
                "a Table input declares an identity, a domain, options or how it is edited"
            )
            .fix("remove them: a Table's widget is its type's"));
        }
        let mut contract = named.input_contract(self.id.clone())?;
        contract.used_when = self.used_when.clone();
        let mut slot = InputSlot::new(contract);
        slot.label = self.label.clone();
        slot.description = self.description.clone();
        slot.default_rows = (self.written_default.as_ref())
            .map(|written| TableRows::read(named, written))
            .transpose()
            .context("reading its default rows")?;
        Ok(slot)
    }

    /// Its slot: its leaf in each dimension where it follows the dimension, its default and
    /// identity read in the one a value is held in.
    fn slot_without_role(&self) -> Result<InputSlot> {
        let follows = self.declared_type.follows_dimension();
        let held_in = if follows {
            Dimension::Three
        } else {
            Dimension::default()
        };
        let slot_type = self.slot_type(held_in)?;
        match slot_type.form() {
            Form::Value => {}
            Form::Function { .. } => return self.function_slot(follows),
            Form::List => {
                return Err(unsupported_error!(
                    "a declared input of type {}",
                    SlotType::Leaf(slot_type)
                ));
            }
        }
        let leaves = ByDimension::try_build(follows, |dimension| self.value_leaf(dimension))?;
        let mut contract = InputSlotContract::of_leaves(self.id.clone(), leaves);
        contract.used_when = self.used_when.clone();
        let default = match self.default()? {
            DeclaredDefault::Value(payload) => Some(payload),
            DeclaredDefault::None | DeclaredDefault::Function(_) => None,
        };
        let (default, editing_spec) = match slot_type.value_type() {
            ValueType::Enum => {
                if !is_default_editing(&self.editing) {
                    return Err(user_error!("an Enum declares how it is edited").fix(
                        "remove `editing`: an Enum is edited by the dropdown of its options",
                    ));
                }
                let options = self.enum_options()?;
                let default = Value::Enum(self.enum_default(default, &options)?);
                (default, EditingSpec::of_options(options))
            }
            value_type => (
                self.default_value(*value_type, default)?,
                self.editing.clone(),
            ),
        };
        let mut slot = InputSlot::new(contract).with_default(default, editing_spec);
        slot.label = self.label.clone();
        slot.description = self.description.clone();
        slot.identity = self.identity_value(&slot, &slot_type)?;
        Ok(slot)
    }

    /// Its identity, read as its default is (an Enum's, an option's id); the
    /// interface's verification refuses one outside its domain.
    fn identity_value(&self, slot: &InputSlot, slot_type: &LeafType) -> Result<Option<Value>> {
        let Some(payload) = &self.identity else {
            return Ok(None);
        };
        Ok(Some(match slot_type.value_type() {
            ValueType::Enum => {
                Value::Enum(self.enum_option(payload, "identity", slot.editing_spec.options())?)
            }
            value_type => self
                .read_value(*value_type, payload)
                .context("reading its identity")?,
        }))
    }

    /// Its leaf in `dimension`, as a value: accepting what its code reads it as, where its
    /// ValueType has a choice, which the uniform write converts a value into (`write_encoded_bytes`);
    /// else what a value holds.
    fn value_leaf(&self, dimension: Dimension) -> Result<LeafInput> {
        let slot_type = self.slot_type(dimension)?;
        let accepted = match self
            .declared_encoding(dimension)?
            .chosen_shader_encoding(&slot_type)?
        {
            Some(declared) => declared,
            None => {
                let value_type = *slot_type.value_type();
                Encoding::of_cpu_value(value_type)
                    .ok_or_else(|| unsupported_error!("a declared input of {value_type:?}"))?
            }
        };
        // An Enum's are its dropdown's (`InputSlot::with_default`); any other ValueType's are
        // refused by the verification.
        let options = if slot_type.value_type() == &ValueType::Enum {
            Vec::new()
        } else {
            self.options.clone()
        };
        Ok(LeafInput {
            slot_type,
            accepts: Accepts::only(accepted),
            same_encoding_as: None,
            domain: self.domain,
            options,
            carrier: Carrier::Data,
        })
    }

    /// A function, an image or a shape: no default value, identity, domain, options nor editing,
    /// which only a value has. Its leaf in each dimension where it `follows` the dimension.
    fn function_slot(&self, follows: bool) -> Result<InputSlot> {
        if self.identity.is_some()
            || self.domain.is_some()
            || !self.options.is_empty()
            || !is_default_editing(&self.editing)
        {
            return Err(user_error!(
                "an image or function input declares an identity, a domain, options or how it is edited"
            )
            .fix("remove them: an image or a function is wired in, never typed"));
        }
        let leaves = ByDimension::try_build(follows, |dimension| {
            let slot_type = self.slot_type(dimension)?;
            // TODO(Particles) an image accepted in every storage a sampled texture holds in its
            // declared space and alpha, rather than converted into 32-bit floats.
            let accepted = self
                .declared_encoding(dimension)?
                .shader_encoding(&slot_type)?;
            Ok(LeafInput {
                slot_type,
                accepts: Accepts::only(accepted),
                same_encoding_as: None,
                domain: None,
                options: Vec::new(),
                carrier: Carrier::Data,
            })
        })?;
        let mut contract = InputSlotContract::of_leaves(self.id.clone(), leaves);
        contract.used_when = self.used_when.clone();
        let mut slot = InputSlot::new(contract);
        slot.label = self.label.clone();
        slot.description = self.description.clone();
        Ok(slot)
    }

    fn default_value(
        &self,
        value_type: ValueType,
        payload: Option<&serde_json::Value>,
    ) -> Result<Value> {
        match payload {
            Some(payload) => self
                .read_value(value_type, payload)
                .context("reading its default"),
            None => Value::default_of_value_type(value_type)
                .with_internal_context(|| format!("a {value_type:?} has no default of its kind")),
        }
    }

    /// `payload` as a value of `value_type`; for a ValueType named without its dimension, written
    /// as a 2D or a 3D value - a rotation as an angle in radians or a quaternion `[x, y, z, w]` -
    /// read in its 3D form (a 2D one gets a z of 0, an angle turns about the z axis), then as
    /// `value_type` reads it (`Value::as_family_member`: a 3D one loses its z in 2D).
    fn read_value(&self, value_type: ValueType, payload: &Json) -> Result<Value> {
        let Some(family) = self.declared_type.family() else {
            return Value::from_payload(value_type, payload);
        };
        let written_in = match (family, payload) {
            (ValueTypeFamily::Rotation, Json::Number(_)) => Some(Dimension::Two),
            (ValueTypeFamily::Rotation, Json::Array(components)) if components.len() == 4 => {
                Some(Dimension::Three)
            }
            (ValueTypeFamily::Rotation, _) => None,
            (_, Json::Array(components)) if components.len() == 2 => Some(Dimension::Two),
            (_, Json::Array(components)) if components.len() == 3 => Some(Dimension::Three),
            (_, _) => None,
        };
        let Some(written_in) = written_in else {
            let fix = match family {
                ValueTypeFamily::Rotation => {
                    "write it as an angle in radians, or a quaternion `[x, y, z, w]`"
                }
                ValueTypeFamily::Direction
                | ValueTypeFamily::Vector
                | ValueTypeFamily::Position
                | ValueTypeFamily::Displacement => {
                    "write it as a 2D or a 3D value, `[0, 1]` or `[0, 1, 0]`"
                }
            };
            return Err(user_error!("a `{family}` written as {payload}").fix(fix));
        };
        let written = Value::from_payload(family.in_dimension(written_in), payload)?;
        let in_three_dimensions = match written_in {
            Dimension::Three => written,
            Dimension::Two => {
                let three = family.in_dimension(Dimension::Three);
                (Value::default_of_value_type(three))
                    .with_internal_context(|| format!("a {three:?} has no default of its kind"))?
                    .with_family_member_set(&written)?
            }
        };
        in_three_dimensions.as_family_member(value_type)
    }

    fn enum_default(
        &self,
        payload: Option<&serde_json::Value>,
        options: &[EnumOption],
    ) -> Result<EnumValue> {
        match payload {
            Some(payload) => self.enum_option(payload, "default", options),
            None => options
                .first()
                .map(EnumValue::from_option)
                .ok_or_else(|| user_error!("an Enum has no option").fix("list its options")),
        }
    }

    /// The option `payload`, its `what` (its default, its identity), names
    /// by its id.
    fn enum_option(
        &self,
        payload: &serde_json::Value,
        what: &str,
        options: &[EnumOption],
    ) -> Result<EnumValue> {
        let listed = || {
            (self.options.iter())
                .map(|option| format!("`{option}`"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        match payload {
            serde_json::Value::String(label) => {
                match options.iter().find(|option| option.as_string == *label) {
                    Some(option) => Ok(EnumValue::from_option(option)),
                    None => Err(user_error!("its {what} `{label}` is none of its options")
                        .fix(format!("pick one of {}", listed()))),
                }
            }
            other => Err(user_error!("its {what} {other} is not an option's id")
                .fix(format!("pick one of {}", listed()))),
        }
    }

    /// A user error when one is listed twice: the dropdown would tell them apart by a suffix the
    /// file never wrote.
    fn enum_options(&self) -> Result<Vec<EnumOption>> {
        for (index, option) in self.options.iter().enumerate() {
            if self
                .options
                .iter()
                .take(index)
                .any(|earlier| earlier == option)
            {
                return Err(user_error!("the option `{option}` is listed twice")
                    .fix("remove one, or rename it"));
            }
        }
        Ok((self.options.iter().zip(0..))
            .map(|(option, as_int)| EnumOption {
                as_int,
                as_string: option.as_str().to_owned(),
            })
            .collect())
    }
}

fn is_default_editing(editing: &EditingSpec) -> bool {
    *editing == EditingSpec::default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::InputKind;
    use crate::prelude::{IntegerValue, NumberValue, Vector2Value};

    #[test]
    fn a_default_is_read_as_its_kind_holds_it() {
        let declared = read(
            r#"[
                {"id": "strength", "type": {"value_type": "Number"}, "default": 9.81},
                {"id": "direction", "type": {"value_type": "Vector2"}, "default": [0, -1]},
                {"id": "gain", "type": {"value_type": "Number"}}
            ]"#,
        );
        let slots = declared_input_slots(&declared).unwrap();
        assert_eq!(slots[0].default, Some(Value::Number(NumberValue(9.81))));
        assert_eq!(
            slots[1].default,
            Some(Value::Vector2(Vector2Value(glam::DVec2::new(0., -1.))))
        );
        assert_eq!(
            slots[2].default,
            Value::default_of_value_type(ValueType::Number)
        );
    }

    #[test]
    fn an_enum_defaults_to_its_named_option_or_its_first() {
        let declared = read(
            r#"[
                {"id": "named", "type": {"value_type": "Enum"}, "options": ["calm", "wild"], "default": "wild"},
                {"id": "first", "type": {"value_type": "Enum"}, "options": ["calm", "wild"]}
            ]"#,
        );
        let slots = declared_input_slots(&declared).unwrap();
        let label = |slot: &InputSlot| match &slot.default {
            Some(Value::Enum(value)) => value.as_str().map(str::to_owned),
            _ => None,
        };
        assert_eq!(label(&slots[0]).as_deref(), Some("wild"));
        assert_eq!(label(&slots[1]).as_deref(), Some("calm"));
    }

    #[test]
    fn a_duplicate_id_is_refused() {
        let declared = read(
            r#"[{"id": "gain", "type": {"value_type": "Number"}}, {"id": "gain", "type": {"value_type": "Integer"}}]"#,
        );
        assert!(declared_input_slots(&declared).is_err());
    }

    #[test]
    fn an_enum_default_none_of_its_options_is_refused() {
        let declared = read(
            r#"[{"id": "mode", "type": {"value_type": "Enum"}, "options": ["calm", "wild"], "default": "wlid"}]"#,
        );
        assert!(declared_input_slots(&declared).is_err());
    }

    #[test]
    fn an_enum_listing_an_option_twice_is_refused() {
        let declared = read(
            r#"[{"id": "mode", "type": {"value_type": "Enum"}, "options": ["calm", "wild", "calm"]}]"#,
        );
        assert!(declared_input_slots(&declared).is_err());
    }

    #[test]
    fn an_enum_declaring_its_editing_is_refused() {
        let declared = read(
            r#"[{"id": "mode", "type": {"value_type": "Enum"}, "options": ["calm"], "editing": {"step": 2}}]"#,
        );
        assert!(declared_input_slots(&declared).is_err());
    }

    #[test]
    fn a_default_of_another_kind_is_refused() {
        let declared =
            read(r#"[{"id": "gain", "type": {"value_type": "Number"}, "default": "loud"}]"#);
        assert!(declared_input_slots(&declared).is_err());
    }

    #[test]
    fn an_unknown_key_is_refused() {
        let misspelt = r#"[{"id": "gain", "type": {"value_type": "Number"}, "defualt": 1}]"#;
        assert!(serde_json::from_str::<Vec<DeclaredInput>>(misspelt).is_err());
    }

    #[test]
    fn an_image_has_straight_alpha_with_alpha_and_none_without() {
        let declared = read(
            r#"[
                {"id": "picture", "type": {"parameters": [{"id": "position", "type": "Position2D"}],
                 "returns": {"type": "Color", "space": "LinearSrgb", "alpha": "Straight"}}},
                {"id": "opaque", "type": {"parameters": [{"id": "position", "type": "Position2D"}], "returns": {"type": "Color", "space": "LinearSrgb"}}}
            ]"#,
        );
        let slots = declared_input_slots(&declared).unwrap();
        let alpha = |slot: &InputSlot| {
            let accepted = slot
                .contract
                .leaf()
                .unwrap()
                .accepts
                .listed(&ValueType::Color);
            match accepted.unwrap().as_slice() {
                [Encoding::Color { alpha, .. }] => *alpha,
                other => panic!("an image accepting {other:?}"),
            }
        };
        assert_eq!(alpha(&slots[0]), AlphaEncoding::Straight);
        assert_eq!(alpha(&slots[1]), AlphaEncoding::Opaque);
    }

    #[test]
    fn a_value_outside_an_input_s_domain_is_fitted_into_it() {
        let declared = read(
            r#"[
                {"id": "mix", "type": {"value_type": "Number"},
                 "domain": {"min": {"Inclusive": 0.0}, "max": {"Inclusive": 1.0}}},
                {"id": "count", "type": {"value_type": "Integer"}, "default": 1,
                 "domain": {"min": {"Inclusive": 1.0}, "max": "Unbounded"}}
            ]"#,
        );
        let slots = declared_input_slots(&declared).unwrap();
        assert_eq!(
            slots[0]
                .fitted_if_outside(&Value::Number(NumberValue(3.0)))
                .unwrap(),
            Some(Value::Number(NumberValue(1.0)))
        );
        assert_eq!(
            slots[0]
                .fitted_if_outside(&Value::Number(NumberValue(0.5)))
                .unwrap(),
            None
        );
        assert_eq!(
            slots[1]
                .fitted_if_outside(&Value::Integer(IntegerValue(-4)))
                .unwrap(),
            Some(Value::Integer(IntegerValue(1)))
        );
    }

    #[test]
    fn a_default_outside_its_domain_or_a_domain_with_no_value_of_the_kind_is_refused() {
        let slots = |json: &str| declared_input_slots(&read(json));
        assert!(
            slots(
                r#"[{"id": "gain", "type": {"value_type": "Number"}, "default": -1.0,
                     "domain": {"min": {"Inclusive": 0.0}, "max": "Unbounded"}}]"#
            )
            .is_err()
        );
        assert!(
            slots(
                r#"[{"id": "count", "type": {"value_type": "Integer"}, "default": 0,
                     "domain": {"min": {"Inclusive": 0.2}, "max": {"Inclusive": 0.8}}}]"#
            )
            .is_err(),
            "no integer in (0.2, 0.8)"
        );
    }

    #[test]
    fn an_identity_is_read_as_its_default_is_and_refused_outside_its_domain() {
        let identity =
            |json: &str| declared_input_slots(&read(json)).map(|slots| slots[0].identity.clone());
        assert_eq!(
            identity(r#"[{"id": "gain", "type": {"value_type": "Number"}, "identity": 1.0}]"#)
                .unwrap(),
            Some(Value::Number(NumberValue(1.0)))
        );
        assert!(
            identity(
                r#"[{"id": "gain", "type": {"value_type": "Number"}, "identity": -1.0,
                     "domain": {"min": {"Inclusive": 0.0}, "max": "Unbounded"}}]"#
            )
            .is_err()
        );
        assert!(
            identity(
                r#"[{"id": "count", "type": {"value_type": "Integer"}, "identity": 0,
                     "domain": {"min": {"Inclusive": 1.0}, "max": "Unbounded"}}]"#
            )
            .is_err(),
            "an integer's identity is checked too"
        );
        assert_eq!(
            identity(r#"[{"id": "mode", "type": {"value_type": "Enum"}, "options": ["calm", "wild"], "identity": "calm"}]"#)
                .unwrap()
                .and_then(|identity| match identity {
                    Value::Enum(option) => option.as_str().map(str::to_owned),
                    _ => None,
                }),
            Some("calm".to_owned())
        );
    }

    #[test]
    fn an_image_with_a_default_is_refused() {
        let declared = read(
            r#"[{"id": "picture", "type": {"parameters": [{"id": "position", "type": "Position2D"}], "returns": {"type": "Color", "space": "Srgb"}}, "default": 1}]"#,
        );
        assert!(declared_input_slots(&declared).is_err());
    }

    /// A function of any ValueType a shader holds is declared as an image is.
    #[test]
    fn a_shape_is_read_as_a_32_bit_distance() {
        let declared = read(
            r#"[{"id": "shape", "type": {"parameters": [{"id": "position", "type": "Position2D"}], "returns": "SignedDistance"}}]"#,
        );
        let slots = declared_input_slots(&declared).unwrap();
        assert_eq!(
            accepted(&slots[0]),
            Encoding::SignedDistance(FloatWidth::F32)
        );
    }

    fn accepted(slot: &InputSlot) -> Encoding {
        let leaf = slot.contract.leaf().unwrap();
        let value_type = leaf.slot_type.value_type();
        leaf.accepts.listed(value_type).unwrap()[0]
    }

    /// Its code reads a colour in the space and alpha it declares, whatever a value holds.
    #[test]
    fn a_colour_is_read_in_its_declared_space_and_alpha() {
        let declared = read(
            r#"[{"id": "tint", "type": {"value_type": "Color", "with_alpha": true}, "space": "LinearSrgb", "alpha": "Premultiplied"}]"#,
        );
        let slots = declared_input_slots(&declared).unwrap();
        assert_eq!(
            accepted(&slots[0]),
            Encoding::Color {
                storage: ColorStorage::float(FloatWidth::F32, ColorRange::Overshoot),
                space: ColorSpace::LinearSrgb,
                alpha: AlphaEncoding::Premultiplied,
            }
        );
    }

    #[test]
    fn a_colour_or_an_angle_declaring_no_encoding_is_refused() {
        for undeclared in [
            r#"[{"id": "tint", "type": {"value_type": "Color", "with_alpha": true}}]"#,
            r#"[{"id": "tint", "type": {"value_type": "Color", "with_alpha": true}, "space": "Srgb"}]"#,
            r#"[{"id": "turn", "type": {"value_type": "Angle"}}]"#,
            r#"[{"id": "picture", "type": {"parameters": [{"id": "position", "type": "Position2D"}], "returns": "Color"}}]"#,
        ] {
            assert!(
                declared_input_slots(&read(undeclared)).is_err(),
                "{undeclared}"
            );
        }
    }

    #[test]
    fn a_part_its_kind_has_not_is_refused() {
        for misplaced in [
            r#"[{"id": "gain", "type": "Number", "unit": "Degrees"}]"#,
            r#"[{"id": "turn", "type": {"value_type": "Angle"}, "unit": "Turns", "space": "Srgb"}]"#,
            r#"[{"id": "picture", "type": {"parameters": [{"id": "p", "type": "Position2D"}], "returns": "Color"}, "space": "Srgb"}]"#,
        ] {
            assert!(
                declared_input_slots(&read(misplaced)).is_err(),
                "{misplaced}"
            );
        }
    }

    /// A colour declaring the alpha its code reads has one.
    #[test]
    fn a_colour_declaring_an_alpha_has_one() {
        let declared =
            read(r#"[{"id": "tint", "type": "Color", "space": "Srgb", "alpha": "Straight"}]"#);
        let slots = declared_input_slots(&declared).unwrap();
        let leaf = slots[0].contract.leaf().unwrap();
        assert!(leaf.slot_type.wrappers().with_alpha);
    }

    #[test]
    fn a_role_is_read_by_its_name_and_only_an_input_part() {
        let declared = read(r#"[{"id": "x", "type": "Number", "role": "modifier.input"}]"#);
        let slots = declared_input_slots(&declared).unwrap();
        assert_eq!(slots[0].contract.input_kind(), InputKind::Role);
        for refused in [
            r#"[{"id": "x", "type": "Number", "role": "modifier.output"}]"#,
            r#"[{"id": "x", "type": "Number", "role": "modifier"}]"#,
        ] {
            assert!(serde_json::from_str::<Vec<DeclaredInput>>(refused).is_err());
        }
    }

    #[test]
    fn an_angle_is_read_in_its_declared_unit() {
        let declared =
            read(r#"[{"id": "turn", "type": {"value_type": "Angle"}, "unit": "Degrees"}]"#);
        assert_eq!(
            accepted(&declared_input_slots(&declared).unwrap()[0]),
            Encoding::Angle {
                width: FloatWidth::F32,
                unit: AngleUnit::Degrees
            }
        );
    }

    /// A function input's default names the entry it places, a role input's too when it is a
    /// string; a value input's is its value.
    #[test]
    fn a_default_names_an_entry_by_its_input_s_type() {
        let declared = read(
            r#"[
                {"id": "shape", "type": {"parameters": [{"id": "p", "type": "Position2D"}], "returns": "SignedDistance"}, "default": "coollab::Disk"},
                {"id": "tint", "type": "Color", "space": "Srgb", "role": "modifier.input", "default": "user::Gradient"},
                {"id": "x", "type": "Number", "role": "transition.progress", "default": 0.25}
            ]"#,
        );
        let slots = declared_input_slots(&declared).unwrap();
        let named = |slot: &InputSlot| {
            (slot.default_function.as_ref()).map(|default| default.entry.to_string())
        };
        assert_eq!(named(&slots[0]).as_deref(), Some("coollab::Disk"));
        assert_eq!(named(&slots[1]).as_deref(), Some("user::Gradient"));
        assert_eq!(named(&slots[2]), None);
        assert_eq!(slots[2].default, Some(Value::Number(NumberValue(0.25))));
        let unnamed = read(
            r#"[{"id": "shape", "type": {"parameters": [{"id": "p", "type": "Position2D"}], "returns": "SignedDistance"}, "default": 1}]"#,
        );
        assert!(declared_input_slots(&unnamed).is_err());
    }

    /// A ValueType named without its dimension is each dimension's own, its default held in its
    /// 3D form, a direction's frame a 3D one's only; a default of neither length is refused.
    #[test]
    fn a_family_follows_the_dimension() {
        let declared = read(
            r#"[{"id": "toward", "type": "Direction", "default": [0, -1], "space": "World"}]"#,
        );
        let slots = declared_input_slots(&declared).unwrap();
        let toward = &slots[0];
        assert!(toward.contract.follows_dimension());
        let held = toward.default.as_ref().unwrap();
        assert_eq!(held.float_components().unwrap(), [0.0, -1.0, 0.0]);
        let in_two = toward.contract.leaf_in(Dimension::Two).unwrap();
        assert_eq!(*in_two.slot_type.value_type(), ValueType::Direction2D);
        let projected = held.as_family_member(ValueType::Direction2D).unwrap();
        assert_eq!(projected.float_components().unwrap(), [0.0, -1.0]);
        let unframed = read(r#"[{"id": "toward", "type": "Direction", "default": [0, -1]}]"#);
        assert!(
            declared_input_slots(&unframed).is_err(),
            "read in 3D in no frame"
        );
        let long = read(r#"[{"id": "toward", "type": "Vector", "default": [0, 0, 0, 1]}]"#);
        assert!(declared_input_slots(&long).is_err());
        let position = read(r#"[{"id": "center", "type": "Position"}]"#);
        assert!(declared_input_slots(&position).is_ok());
    }

    /// A 3D default keeps its z while its input is placed in 2D; an input naming no family
    /// follows no dimension.
    #[test]
    fn a_dimension_generic_input_holds_its_3d_default() {
        let declared = read(
            r#"[{"id": "offset", "type": "Displacement", "default": [1, 2, 3]}, {"id": "size", "type": "Number"}]"#,
        );
        let slots = declared_input_slots(&declared).unwrap();
        let offset = &slots[0];
        assert!(offset.contract.follows_dimension());
        assert_eq!(
            offset.default.as_ref().unwrap().float_components().unwrap(),
            [1.0, 2.0, 3.0]
        );
        assert!(!slots[1].contract.follows_dimension());
        let mixed = r#"[{"id": "field", "type": {"parameters": [{"id": "p", "type": "Position"}], "returns": "Vector2"}}]"#;
        assert!(serde_json::from_str::<Vec<DeclaredInput>>(mixed).is_err());
    }

    /// A slot of a generic parameter reads its binding as a shader works on it: what it declares
    /// for it is `working_shader_encoding`, for every ValueType a shader reads a declared one of.
    #[test]
    fn the_working_declaration_is_the_working_shader_encoding() {
        use strum::IntoEnumIterator;
        for value_type in ValueType::iter() {
            let leaf = LeafType::single(value_type).with_alpha_if(value_type.is_color());
            let declared = DeclaredEncoding::working(value_type);
            let (Ok(declared), Ok(working)) = (
                declared.shader_encoding(&declared.with_implied_alpha(leaf.clone())),
                crate::working_shader_encoding(&leaf),
            ) else {
                continue;
            };
            assert_eq!(declared, working, "{value_type:?}");
        }
    }

    /// `T` reads as a generic parameter, bound to a colour a value of it read in linear light,
    /// premultiplied; one declaring an encoding beside it is refused.
    #[test]
    fn a_generic_input_is_read_once_bound() {
        let declared = &read(r#"[{"id": "a", "type": "T"}]"#)[0];
        assert!(declared.declared_type.generic().is_some());
        assert!(declared_input_slots(std::slice::from_ref(declared)).is_err());
        let as_colour = declared.bound(|_| Ok(ValueType::Color)).unwrap();
        let encoding = as_colour.shader_encoding(Dimension::Two).unwrap();
        assert_eq!(
            encoding,
            crate::working_shader_encoding(&LeafType::single(ValueType::Color).with_alpha())
                .unwrap()
        );
        let with_space = &read(r#"[{"id": "a", "type": "T", "space": "Srgb"}]"#)[0];
        assert!(with_space.bound(|_| Ok(ValueType::Color)).is_err());
    }

    fn read(json: &str) -> Vec<DeclaredInput> {
        serde_json::from_str(json).unwrap()
    }
}
