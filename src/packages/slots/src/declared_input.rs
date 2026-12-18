//! An input as a file declares it, by hand: one object of an ordered array, keyed by its `id`.

use crate::prelude::{EnumOption, EnumValue, Value};
use crate::{
    AcceptedEncodings, AlphaEncoding, AngleUnit, Bounds, ByDimension, Carrier, ClockRole,
    CodeEncoding, ColorAccepts, ColorSpaceId, Condition, CoordinateFrame, DeclaredType, Dimension,
    DirectionRemap, Domain, EditingSpec, Encoding, Form, GenericName, InheritedRole, InputFields,
    InputPart, InputSlot, InputSlotContract, Interface, LeafInput, LeafType, OptionId,
    RadianceUnit, ReadPoint, Role, SlotId, SlotType, SubtypeReading, TimeEncodingUnit, ValueType,
    ValueTypeFamily, read_by_dimension, read_optional_by_dimension,
};
use crate::{
    DeclaredLeaf, DeclaredValueType, DefaultFunction, DefaultInput, LibraryEntryId, NamedTable,
    TableRows,
};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::collections::BTreeMap;
use std::fmt;
use strum::IntoEnumIterator;
use utils::{OptionExt, Result, ResultExt, to_title_case, unsupported_error, user_error};

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeclaredInput {
    pub id: SlotId,
    /// It and the fields below read `read_by_dimension` may be written per dimension, on an
    /// input following the dimension.
    #[serde(default, deserialize_with = "read_optional_by_dimension")]
    pub label: Option<ByDimension<String>>,
    #[serde(default, deserialize_with = "read_optional_by_dimension")]
    pub description: Option<ByDimension<String>>,
    #[serde(rename = "type")]
    pub declared_type: DeclaredType,
    /// The role it plays: an archetype's part, or `particle_shape`.
    #[serde(default)]
    pub role: Option<DeclaredInputRole>,
    /// What it starts at, as written ([`DeclaredInput::default`]).
    #[serde(
        default,
        rename = "default",
        deserialize_with = "read_optional_by_dimension"
    )]
    pub written_default: Option<ByDimension<serde_json::Value>>,
    /// The value at which it leaves what it acts on unchanged, written as a value `default` is
    /// (`InputFields::identity`).
    #[serde(default, deserialize_with = "read_optional_by_dimension")]
    pub identity: Option<ByDimension<serde_json::Value>>,
    #[serde(default, deserialize_with = "read_optional_by_dimension")]
    pub domain: Option<ByDimension<Domain>>,
    /// An Enum's options, as the slot's contract lists them.
    #[serde(default)]
    pub options: Vec<OptionId>,
    /// Refused on an Enum, whose editing is always the dropdown of its options.
    #[serde(default, deserialize_with = "read_by_dimension")]
    pub editing: ByDimension<EditingSpec>,
    /// When it is used, read from another input's value; always when absent, unless the file
    /// kind derives it.
    #[serde(default)]
    pub used_when: Option<Condition>,
    /// An image input's - a function of one `Position2D`: how far from the point its function is
    /// evaluated at its code calls it. Needed only where its code calls it elsewhere
    /// (`compiler`'s `calls_elsewhere`).
    #[serde(default)]
    pub bounds: Option<Bounds>,
    /// The widget it shows while nothing is wired into it, where it overrides the one its type
    /// and role choose ([`DeclaredInput::widget`]).
    #[serde(default)]
    pub widget: Option<Widget>,
    /// What its code reads it in, beyond what a WGSL type says.
    #[serde(flatten)]
    pub encoding: DeclaredEncoding,
    /// Whether its type named a generic parameter, now bound ([`Self::bound`]): a number written
    /// for it is then each component of what it is bound to ([`Value::splat`]).
    #[serde(skip)]
    pub is_bound_generic: bool,
}

/// The widget an input shows while nothing is wired into it ([`DeclaredInput::widget`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Widget {
    /// A picker of the function it places: its `default` names a function.
    Function,
    /// Its type's value widget: its `default` is a value.
    Value,
}

/// A role an input declares it plays, written by its name: an archetype's input part
/// (`modifier.input`), an inherited role a file may name ([`declarable_inherited_roles`]: a part
/// of its caller's clock, `current_time`, the render size...), which its caller gives it as a
/// graph's Time is - still a pin, dimmed, which a wire overrides - or `particle_shape`
/// ([`Role::ParticleShape`]).
#[derive(Clone, PartialEq, Eq, Debug, Deserialize)]
#[serde(try_from = "String")]
pub enum DeclaredInputRole {
    Part(InputPart),
    Inherited(InheritedRole),
    ParticleShape,
}

impl DeclaredInputRole {
    pub fn role(&self) -> Role {
        match self {
            DeclaredInputRole::Part(part) => Role::Archetype(part.part()),
            DeclaredInputRole::Inherited(role) => Role::Inherited(role.clone()),
            DeclaredInputRole::ParticleShape => Role::ParticleShape,
        }
    }

    /// The archetype part it is, if one.
    pub fn archetype_part(&self) -> Option<InputPart> {
        match self {
            DeclaredInputRole::Part(part) => Some(*part),
            DeclaredInputRole::Inherited(_) | DeclaredInputRole::ParticleShape => None,
        }
    }
}

impl TryFrom<String> for DeclaredInputRole {
    type Error = utils::Error;
    fn try_from(name: String) -> Result<Self> {
        if name == Role::ParticleShape.to_string() {
            return Ok(DeclaredInputRole::ParticleShape);
        }
        if let Some(role) =
            declarable_inherited_roles().find(|role| role.slot_id().as_str() == name)
        {
            return Ok(DeclaredInputRole::Inherited(role));
        }
        InputPart::try_from(name).map(DeclaredInputRole::Part)
    }
}

/// The inherited roles a file may name for an input to play: those a scene reads of what its
/// caller is shown at. The others only a caller's own machinery reads (`viewed_arguments`,
/// `output_storage`, `placement`), or need more than a name (`audio`, its history).
fn declarable_inherited_roles() -> impl Iterator<Item = InheritedRole> {
    (ClockRole::iter().map(InheritedRole::Clock)).chain([
        InheritedRole::CurrentDate,
        InheritedRole::render_size(),
        InheritedRole::RenderAspectRatio,
        InheritedRole::TickProgress,
    ])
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
    /// The entry a function input, or a picker, places while nothing is wired into it,
    /// written with its package (`"coollab::Disk"`), and what it sets of that function's unwired
    /// inputs (`{function: "coollab::Keyframes", inputs: {keys: [..]}}`), a function input of its
    /// own to a function written the same way, nested.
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

/// The default function `written` names, a string or an object `{function, inputs}`, each of
/// whose inputs written as such an object is a function of its own, nested.
fn read_default_function(written: &serde_json::Value) -> Result<DefaultFunction> {
    let fix = r#"name the function it places with its package, `default: "coollab::Disk"`, or `default: {function: "coollab::Keyframes", inputs: {keys: [..]}}` to set its inputs"#;
    match written {
        serde_json::Value::String(reference) => Ok(DefaultFunction::of_entry(
            reference.parse().context("its default names no entry")?,
        )),
        serde_json::Value::Object(object) => {
            let written: WrittenDefaultFunction =
                serde_json::from_value(serde_json::Value::Object(object.clone()))
                    .context("reading its default function")
                    .fix(fix)?;
            let mut inputs = BTreeMap::new();
            for (id, value) in written.inputs {
                let nests =
                    (value.as_object()).is_some_and(|object| object.contains_key("function"));
                let input = if nests {
                    DefaultInput::Function(
                        read_default_function(&value)
                            .with_context(|| format!("the function its input '{id}' places"))?,
                    )
                } else {
                    DefaultInput::Value(value)
                };
                inputs.insert(id, input);
            }
            Ok(DefaultFunction {
                entry: (written.function.parse()).context("its default names no entry")?,
                inputs,
            })
        }
        _ => Err(user_error!("its default names no entry").fix(fix)),
    }
}

/// The parts of an encoding a file declares its code reads a value in: what a WGSL type cannot
/// say, each a key of its own beside the value's type ([`DeclaredEncoding::KEYS`]) - a colour's
/// `space` and `alpha`, the `unit` of a ValueType measured in one, a 3D direction's `frame`.
/// Required for a ValueType whose encoding has that choice (`ValueType::has_encoding_choice`),
/// refused for any other. Shared by every declaration of a value - an input, an output, a
/// function's parameter or returned value, a simulation's attribute - which flattens it among its
/// own keys.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeclaredEncoding {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<DeclaredSpace>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha: Option<AlphaEncoding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<DeclaredUnit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<CoordinateFrame>,
}

/// A colour's `space` as a file declares it: one space, or the one an Enum input of type `ColorSpace`
/// holds (`space: {input: "space"}`), known only at runtime, so changing it never recompiles.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DeclaredSpace {
    Literal(ColorSpaceId),
    Input { input: SlotId },
}

/// A `unit` as a file writes it, of whichever ValueType's unit axis: read against the declared
/// ValueType's own when its encoding is chosen ([`DeclaredEncoding::chosen_shader_encoding`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DeclaredUnit {
    Angle(AngleUnit),
    Radiance(RadianceUnit),
    Time(TimeEncodingUnit),
}

impl fmt::Display for DeclaredUnit {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DeclaredUnit::Angle(unit) => write!(formatter, "{unit:?}"),
            DeclaredUnit::Radiance(unit) => write!(formatter, "{unit:?}"),
            DeclaredUnit::Time(unit) => write!(formatter, "{unit:?}"),
        }
    }
}

impl DeclaredEncoding {
    /// The keys it reads, as a file writes them.
    pub const KEYS: [&str; 4] = ["space", "alpha", "unit", "frame"];

    /// The keys it reads, joined for a message: "`space`, `alpha`, `unit` or `frame`".
    pub fn keys_listed() -> String {
        let named: Vec<String> = Self::KEYS.iter().map(|key| format!("`{key}`")).collect();
        listed_with_or(&named)
    }

    /// The encoding a shader reads a value of `slot_type` in, as declared: a colour with its
    /// `space` (an RGB one overshooting), with its `alpha` when it has one; an angle or a 2D
    /// rotation in its `unit`; `Radiance` in its `unit`, relative to the reference white unless
    /// it says; a 3D direction in its `frame`; a time or a duration in seconds, its one encoding
    /// in a shader. `None` for a ValueType with no choice, which its WGSL type says. A user error
    /// naming the key missing, one its ValueType has no use for, or a unit not of its ValueType.
    pub fn chosen_shader_encoding(&self, slot_type: &LeafType) -> Result<Option<Encoding>> {
        let value_type = *slot_type.value_type();
        let DeclaredEncoding {
            space,
            alpha,
            unit,
            frame,
        } = self.clone();
        let unit_of = |valid: &[DeclaredUnit]| -> Result<Option<DeclaredUnit>> {
            match unit {
                Some(declared) if !valid.contains(&declared) => Err(user_error!(
                    "it declares the `unit` {declared}, which is no unit of a {}",
                    value_type.label()
                )
                .fix(format!("declare one of {}", units_listed(valid)))),
                declared => Ok(declared),
            }
        };
        Ok(Some(match value_type {
            ValueType::Color => {
                self.verify_reads_only(value_type, &["space", "alpha"])?;
                let Some(space) = space else {
                    return Err(user_error!(
                        "it declares no colour `space`, the one its code reads the colour in"
                    )
                    .fix(r#"add `space: "linear_srgb"` to read it in linear light, where colours blend and add up, `space: "srgb"` to read it as a picker shows it, or `space: "oklab"` or `space: "oklch"`"#));
                };
                let DeclaredSpace::Literal(space) = space else {
                    return Err(user_error!(
                        "its colour space is an input's, known only at runtime, which only a Brick's code reads"
                    )
                    .fix(r#"declare one space: `space: "linear_srgb"`"#));
                };
                Encoding::color(space.overshooting(), declared_alpha(slot_type, alpha)?)
            }
            ValueType::Angle | ValueType::Rotation2D => {
                self.verify_reads_only(value_type, &["unit"])?;
                let valid = AngleUnit::iter()
                    .map(DeclaredUnit::Angle)
                    .collect::<Vec<_>>();
                let Some(DeclaredUnit::Angle(unit)) = unit_of(&valid)? else {
                    return Err(user_error!(
                        "it declares no `unit`, the one its code reads the angle in"
                    )
                    .fix(r#"add `unit: "Radians"`, what WGSL's `sin` and `cos` take, or `unit: "Degrees"`, or `unit: "Turns"`"#));
                };
                match value_type {
                    ValueType::Angle => Encoding::Angle { unit },
                    _ => Encoding::Rotation2D { unit },
                }
            }
            ValueType::Direction3D => {
                self.verify_reads_only(value_type, &["frame"])?;
                let Some(frame) = frame else {
                    return Err(user_error!(
                        "it declares no `frame`, the one its code reads the direction in"
                    )
                    .fix(r#"add `frame: "World"`, the scene's"#));
                };
                Encoding::Direction3D {
                    frame,
                    remap: DirectionRemap::None,
                }
            }
            // Seconds in a float: a shader holds a time no other way.
            ValueType::TimePoint | ValueType::Duration => {
                self.verify_reads_only(value_type, &["unit"])?;
                unit_of(&[DeclaredUnit::Time(TimeEncodingUnit::Seconds)])?;
                let unit = TimeEncodingUnit::Seconds;
                match value_type {
                    ValueType::TimePoint => Encoding::TimePoint { unit },
                    _ => Encoding::Duration { unit },
                }
            }
            ValueType::Radiance => {
                self.verify_reads_only(value_type, &["alpha", "unit"])?;
                let valid = RadianceUnit::iter()
                    .map(DeclaredUnit::Radiance)
                    .collect::<Vec<_>>();
                let unit = match unit_of(&valid)? {
                    Some(DeclaredUnit::Radiance(unit)) => unit,
                    Some(DeclaredUnit::Angle(_) | DeclaredUnit::Time(_)) | None => {
                        RadianceUnit::Relative
                    }
                };
                Encoding::Radiance {
                    unit,
                    alpha: declared_alpha(slot_type, alpha)?,
                }
            }
            _ => {
                self.verify_reads_only(value_type, &[])?;
                return Ok(None);
            }
        }))
    }

    /// Refuses each key it declares but `read`, the keys a `value_type` reads: a user error
    /// naming the first.
    fn verify_reads_only(&self, value_type: ValueType, read: &[&str]) -> Result<()> {
        let declared = [
            self.space.is_some(),
            self.alpha.is_some(),
            self.unit.is_some(),
            self.frame.is_some(),
        ];
        let unread = (Self::KEYS.iter().zip(declared))
            .find(|(key, declared)| *declared && !read.contains(key));
        let Some((key, _)) = unread else {
            return Ok(());
        };
        let fix = match *key {
            "unit" => format!("remove `unit`: a {} has none", value_type.label()),
            key => format!("remove `{key}`"),
        };
        Err(user_error!(
            "it declares a `{key}`, which a {} has not",
            value_type.label()
        )
        .fix(fix))
    }

    /// The encoding a shader reads a value of `slot_type` in: as declared where its
    /// ValueType has a choice ([`Self::chosen_shader_encoding`]), its ValueType's own otherwise
    /// (`Encoding::of_shader_value`).
    pub fn shader_encoding(&self, slot_type: &LeafType) -> Result<Encoding> {
        match self.chosen_shader_encoding(slot_type)? {
            Some(declared) => Ok(declared),
            None => {
                let value_type = *slot_type.value_type();
                Encoding::of_shader_value(value_type)
                    .ok_or_else(|| unsupported_error!("a {value_type:?} read by a shader"))
            }
        }
    }

    /// The encoding code reads or computes a value of `slot_type` in: a colour in the space an
    /// input names, known only at runtime, held premultiplied; else its shader encoding
    /// ([`Self::shader_encoding`]). A user error for such a colour declared straight.
    pub fn code_encoding(&self, slot_type: &LeafType) -> Result<CodeEncoding> {
        if *slot_type.value_type() != ValueType::Color || self.space_input().is_none() {
            return Ok(CodeEncoding::Fixed(self.shader_encoding(slot_type)?));
        }
        self.verify_reads_only(ValueType::Color, &["space", "alpha"])?;
        let alpha = declared_alpha(slot_type, self.alpha)?;
        if alpha == AlphaEncoding::Straight {
            return Err(user_error!(
                "it reads a colour straight in a space chosen at runtime"
            )
            .fix(r#"declare `alpha: "Premultiplied"`: a colour whose space is chosen at runtime is held premultiplied"#));
        }
        Ok(CodeEncoding::ColorSpaceAtRuntime { alpha })
    }

    /// What an input of `slot_type` declaring it accepts, and the encoding code reading it reads
    /// it in: a colour in the space an input names, or the one encoding it chooses
    /// ([`Self::chosen_shader_encoding`]), else `unchosen`'s, for a ValueType with no choice.
    fn accepted_and_code_encodings(
        &self,
        slot_type: &LeafType,
        unchosen: impl FnOnce() -> Result<Encoding>,
    ) -> Result<(AcceptedEncodings, CodeEncoding)> {
        if let (Some(space), code @ CodeEncoding::ColorSpaceAtRuntime { alpha }) =
            (self.space_input(), self.code_encoding(slot_type)?)
        {
            let accepted = ColorAccepts::in_space_of(space.clone(), alpha);
            return Ok((AcceptedEncodings::Color(accepted), code));
        }
        let encoding = match self.chosen_shader_encoding(slot_type)? {
            Some(chosen) => chosen,
            None => unchosen()?,
        };
        Ok((AcceptedEncodings::only(encoding), encoding.into()))
    }

    /// The input naming its colour's space, when it declares one (`space: {input: "space"}`).
    pub fn space_input(&self) -> Option<&SlotId> {
        match &self.space {
            Some(DeclaredSpace::Input { input }) => Some(input),
            Some(DeclaredSpace::Literal(_)) | None => None,
        }
    }

    /// What a slot declares to read a value of `encoding` in as near it as a declaration can say:
    /// its space and alpha, its unit, its frame. A time is read in seconds, the one unit code reads
    /// it in, and a direction's remap is left out, which no declaration names.
    pub fn nearest_to(encoding: &Encoding) -> Self {
        let none = Self::default();
        match *encoding {
            Encoding::Color { space, alpha } => Self {
                space: Some(DeclaredSpace::Literal(space.id())),
                alpha: alpha.has_alpha().then_some(alpha),
                ..none
            },
            Encoding::Radiance { unit, alpha } => Self {
                unit: Some(DeclaredUnit::Radiance(unit)),
                alpha: alpha.has_alpha().then_some(alpha),
                ..none
            },
            Encoding::Angle { unit } | Encoding::Rotation2D { unit } => Self {
                unit: Some(DeclaredUnit::Angle(unit)),
                ..none
            },
            Encoding::Direction3D { frame, .. } => Self {
                frame: Some(frame),
                ..none
            },
            // An encoding of no choice code declares, which its ValueType says.
            _ => none,
        }
    }
}

/// The encoding code reads a value of `encoding`'s ValueType in nearest `encoding`
/// ([`DeclaredEncoding::nearest_to`]): `encoding` itself where code can read it. An unsupported
/// error for a ValueType a shader holds no way.
pub fn nearest_code_encoding(encoding: &Encoding) -> Result<Encoding> {
    let leaf = LeafType::holding(encoding, Form::Value);
    DeclaredEncoding::nearest_to(encoding).shader_encoding(&leaf)
}

/// `units` written as a file declares them, for a message: "`Radians`, `Degrees` or `Turns`".
fn units_listed(units: &[DeclaredUnit]) -> String {
    let named: Vec<String> = units.iter().map(|unit| format!("`{unit}`")).collect();
    listed_with_or(&named)
}

/// `items` joined by commas, the last by "or".
fn listed_with_or(items: &[String]) -> String {
    match items.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        Some((last, _)) => last.clone(),
        None => String::new(),
    }
}

/// The alpha a colour of `slot_type` is read with, `declared` beside it: required, straight or
/// premultiplied, when it has one; refused when it has none.
fn declared_alpha(slot_type: &LeafType, declared: Option<AlphaEncoding>) -> Result<AlphaEncoding> {
    match (slot_type.wrappers().with_alpha, declared) {
        (true, Some(alpha @ (AlphaEncoding::Straight | AlphaEncoding::Premultiplied))) => {
            Ok(alpha)
        }
        (true, Some(AlphaEncoding::Opaque) | None) => Err(user_error!(
            "it declares no `alpha`, the one its code reads the colour's in"
        )
        .fix(r#"add `alpha: "Straight"` to read the colour as it is, its alpha beside it, or `alpha: "Premultiplied"` to read it multiplied by its alpha"#)),
        (false, Some(_)) => Err(user_error!(
            "it declares an `alpha`, which a {} without one has not",
            slot_type.value_type().label()
        )
        .fix("remove `alpha`")),
        (false, None) => Ok(AlphaEncoding::Opaque),
    }
}

/// The function a file kind places for an unwired picker playing a role, of a type; `None` where
/// none does.
pub type StandIn = dyn Fn(Option<&Role>, &LeafType) -> Result<Option<LibraryEntryId>>;

/// The inputs `declared` declares, in order, verified as an interface's are (unique ids, options
/// only on an Enum, a domain within its ValueType's), their conditions aside: one may name an
/// input the file kind adds (a particle rule's `drive_color`), so the interface built of them
/// verifies those. One naming a ValueType without its dimension follows the dimension
/// (`InputSlotContract::follows_dimension`), which a placement binds - to what is wired into it in
/// a graph, to its system's in a particle scene - its default and identity held in their 3D form,
/// so a flip of dimension loses nothing of them; a user error where it would be refused in either
/// dimension (a `Direction` declaring no `frame`, which a 3D one is read in). Each shows the
/// widget [`DeclaredInput::widget`] decides, `stand_in` the function the file kind places for an
/// input playing a role, of a type (`None` where none does); a picker's default function the one
/// it declares, else its stand-in; a user error on a picker of a single value with neither. Each
/// leaf is `read_by` what the file kind says: [`Carrier::Code`] for a Brick's, whose code reads it
/// in the encoding it declares (`LeafInput::code_encoding`) - but a part of the clock, always data,
/// and a function, always code.
pub fn declared_input_slots(
    declared: &[DeclaredInput],
    read_by: Carrier,
    stand_in: &StandIn,
) -> Result<Vec<InputSlot>> {
    let inputs = declared
        .iter()
        .map(|input| {
            (input.slot(read_by, stand_in)).with_context(|| format!("in input `{}`", input.id))
        })
        .collect::<Result<Vec<_>>>()?;
    verify_inherited_roles_played_once(declared)?;
    let unconditioned = (inputs.iter().cloned())
        .map(|mut input| {
            input.contract.used_when = None;
            input
        })
        .collect();
    Interface {
        inputs: unconditioned,
        outputs: Vec::new(),
    }
    .verify()?;
    Ok(inputs)
}

/// Errors on two inputs playing one inherited role: one parameter would play both, so a wire
/// into either pin would feed both.
fn verify_inherited_roles_played_once(declared: &[DeclaredInput]) -> Result<()> {
    let roles: Vec<&InheritedRole> = (declared.iter())
        .filter_map(|input| match &input.role {
            Some(DeclaredInputRole::Inherited(role)) => Some(role),
            _ => None,
        })
        .collect();
    for (index, role) in roles.iter().enumerate() {
        if roles[..index]
            .iter()
            .any(|earlier| earlier.is_same_role_as(role))
        {
            return Err(user_error!("two inputs play the {role} role")
                .fix("keep one of them, and read it wherever both were read"));
        }
    }
    Ok(())
}

/// `declared`, the encoding code reading a leaf reads it in, where it is `read_by` code.
fn read_by_code(read_by: Carrier, declared: CodeEncoding) -> Option<CodeEncoding> {
    match read_by {
        Carrier::Code => Some(declared),
        Carrier::Data => None,
    }
}

impl DeclaredInput {
    /// It, the generic parameter its type names bound to `binding_of` it ([`DeclaredType::bound`]).
    pub fn bound(&self, binding_of: impl Fn(&GenericName) -> Result<Encoding>) -> Result<Self> {
        let (declared_type, encoding) = (self.declared_type)
            .bound(self.encoding.clone(), binding_of)
            .with_context(|| format!("in input `{}`", self.id))?;
        Ok(Self {
            declared_type,
            encoding,
            is_bound_generic: self.is_bound_generic
                || matches!(self.declared_type, DeclaredType::Generic(_)),
            ..self.clone()
        })
    }

    /// The encoding its code reads it in, in `dimension`
    /// ([`DeclaredEncoding::shader_encoding`]).
    pub fn shader_encoding(&self, dimension: Dimension) -> Result<Encoding> {
        self.declared_encoding(dimension)?
            .shader_encoding(&self.slot_type(dimension)?)
    }

    /// The encoding its code reads it in, in `dimension`, its space known only at runtime where
    /// another input names it ([`DeclaredEncoding::code_encoding`]).
    pub fn code_encoding(&self, dimension: Dimension) -> Result<CodeEncoding> {
        self.declared_encoding(dimension)?
            .code_encoding(&self.slot_type(dimension)?)
    }

    /// Its type in `dimension`, a colour declaring an alpha having one.
    pub fn slot_type(&self, dimension: Dimension) -> Result<LeafType> {
        (self.declared_type).leaf_type(&self.declared_encoding(dimension)?, dimension)
    }

    /// Whether it plays an archetype's input part.
    pub fn plays_a_part(&self) -> bool {
        (self.role.as_ref()).is_some_and(|role| role.archetype_part().is_some())
    }

    /// The widget it shows while nothing is wired into it: the one it writes; else a function
    /// input's picker; else a picker for an input playing a subject part
    /// ([`crate::ArchetypePart::is_subject`]) a function stands in for, by its role and its type
    /// (`stand_in`, the format's table); else its type's value widget, a Sine's `x` and a
    /// transition's progress included. With the stand-in it asked `stand_in` for, where it did:
    /// the function a subject's picker places. A user error on a function input writing a value
    /// widget.
    pub fn widget(&self, stand_in: &StandIn) -> Result<(Widget, Option<LibraryEntryId>)> {
        let is_function = matches!(self.declared_type, DeclaredType::Function(_));
        match (self.widget, is_function) {
            (Some(Widget::Value), true) => Err(user_error!(
                "it writes `widget: \"value\"`, but a function input has no value to edit"
            )
            .fix("remove `widget`, or make its type a single value")),
            (Some(widget), _) => Ok((widget, None)),
            (None, true) => Ok((Widget::Function, None)),
            (None, false) => {
                let input_part = self
                    .role
                    .as_ref()
                    .and_then(DeclaredInputRole::archetype_part);
                let is_subject =
                    input_part.is_some_and(|input_part| input_part.part().is_subject());
                // A generic one starting at a value keeps its value widget whatever it is bound
                // to: Multiply's `b: 1` multiplies a position by 1, as it multiplies a number.
                if !is_subject || (self.is_bound_generic && self.writes_a_default_value()) {
                    return Ok((Widget::Value, None));
                }
                let role = self.role.as_ref().map(DeclaredInputRole::role);
                Ok(
                    match stand_in(role.as_ref(), &self.slot_type(Dimension::Two)?)? {
                        Some(entry) => (Widget::Function, Some(entry)),
                        None => (Widget::Value, None),
                    },
                )
            }
        }
    }

    /// What it starts at in `dimension`, its `default` read as `widget` says: under a picker, the
    /// entry it places, written with its package (`"coollab::Disk"`) or as an object
    /// `{function, inputs}`, the second setting some of its unwired inputs; under a value widget,
    /// a value - an Enum's option, a colour's channels.
    pub fn default(&self, dimension: Dimension, widget: Widget) -> Result<DeclaredDefault<'_>> {
        let Some(written) = &self.written_default else {
            return Ok(DeclaredDefault::None);
        };
        let written = written.get(dimension);
        match (widget, &self.declared_type) {
            (Widget::Function, DeclaredType::Function(_)) => {
                read_default_function(written).map(DeclaredDefault::Function)
            }
            (Widget::Function, _) => (read_default_function(written)
                .map(DeclaredDefault::Function))
            .fix(r#"write `widget: "value"` to start it at a value, edited by its type's widget"#),
            (Widget::Value, _) => Ok(DeclaredDefault::Value(written)),
        }
    }

    /// What it declares of its encoding in `dimension`: beside its type for a single value,
    /// inside what a function returns for a function.
    fn declared_encoding(&self, dimension: Dimension) -> Result<DeclaredEncoding> {
        (self.declared_type).encoding(self.encoding.clone(), dimension)
    }

    /// Whether it writes a field per dimension ([`read_by_dimension`]), which only an input
    /// following the dimension may.
    fn writes_a_field_per_dimension(&self) -> bool {
        (self.label.as_ref()).is_some_and(ByDimension::follows_dimension)
            || (self.description.as_ref()).is_some_and(ByDimension::follows_dimension)
            || (self.written_default.as_ref()).is_some_and(ByDimension::follows_dimension)
            || (self.identity.as_ref()).is_some_and(ByDimension::follows_dimension)
            || (self.domain.as_ref()).is_some_and(ByDimension::follows_dimension)
            || self.editing.follows_dimension()
    }

    /// Whether its `default` is written as a value, a number or a list of them, never the function
    /// a picker places, a string or an object.
    fn writes_a_default_value(&self) -> bool {
        (self.written_default.as_ref()).is_some_and(|written| {
            written.iter().all(|written| {
                matches!(
                    written,
                    serde_json::Value::Number(_) | serde_json::Value::Array(_)
                )
            })
        })
    }

    /// Whether it declares an identity, a domain or how it is edited, which only a value has.
    fn declares_what_only_a_value_has(&self) -> bool {
        self.identity.is_some()
            || self.domain.is_some()
            || !self.options.is_empty()
            || self
                .editing
                .iter()
                .any(|editing| !is_default_editing(editing))
    }

    fn slot(&self, read_by: Carrier, stand_in: &StandIn) -> Result<InputSlot> {
        if let Some(DeclaredInputRole::Inherited(role)) = &self.role {
            return self.inherited_slot(role);
        }
        let (widget, subject_stand_in) = self.widget(stand_in)?;
        let role = self.role.as_ref().map(DeclaredInputRole::role);
        if self.writes_a_field_per_dimension() && !self.declared_type.follows_dimension() {
            return Err(user_error!(
                "it writes a field per dimension, `2d` and `3d`, but its type is the same in both"
            )
            .fix("write that field once, or name its type without its dimension (`Direction`)"));
        }
        // In 2D, where a `Position` is a `Position2D`: only a region of the 2D frame is baked.
        let is_an_image = matches!(self.declared_type, DeclaredType::Function(_))
            && self
                .slot_type(Dimension::Two)?
                .is_function_of_a_position_2d();
        if self.bounds.is_some() && !is_an_image {
            return Err(user_error!(
                "it declares `bounds`, but only an image input - a function of one `Position2D` - is read over a region of the scene"
            )
            .fix("remove them, or make it a function of one `Position2D`"));
        }
        let mut slot = match &self.declared_type {
            DeclaredType::Table(table) => self.table_slot(&table.named()?)?,
            DeclaredType::Value(_) | DeclaredType::Function(_) | DeclaredType::Generic(_) => {
                // A function is code its reader calls, even in a reader taking its values as
                // data (a particle rule's), so a scene placed into it passes it the arguments it
                // is called with (`373-Rule Function Inputs.md`).
                let read_by = match &self.declared_type {
                    DeclaredType::Function(_) => Carrier::Code,
                    _ => read_by,
                };
                self.slot_without_role(read_by, widget)?
            }
        };
        if let Some(role) = &self.role {
            slot.contract = slot.contract.with_role(role.role());
        }
        if let Some(ByDimension::Each(_)) = &self.written_default {
            let places_a_function = |dimension| {
                (self.default(dimension, widget))
                    .map(|default| matches!(default, DeclaredDefault::Function(_)))
            };
            if places_a_function(Dimension::Two)? || places_a_function(Dimension::Three)? {
                return Err(user_error!(
                    "its default is written per dimension, and places a function in one of them"
                )
                .fix("place one function in both dimensions, or write a value in each"));
            }
        }
        if let DeclaredDefault::Function(entry) = self.default(Dimension::Two, widget)? {
            slot.default_function = Some(entry);
        }
        if widget == Widget::Function
            && slot.default_function.is_none()
            && let Some(leaf) = slot.contract.leaf_in(Dimension::Two)
        {
            let entry = match subject_stand_in {
                Some(entry) => Some(entry),
                None => stand_in(role.as_ref(), &leaf.slot_type)?,
            };
            if entry.is_none() && *leaf.slot_type.form() == Form::Value {
                return Err(user_error!(
                    "it is a picker, but no function stands in for a {}",
                    leaf.slot_type.value_type().label()
                )
                .fix("write the function it places as its `default`"));
            }
            slot.default_function = entry.map(DefaultFunction::of_entry);
        }
        slot.widget = widget;
        Ok(slot)
    }

    /// Its slot, a Table input taking a `named` Table, starting as the rows its default writes:
    /// no identity, domain, options nor editing, which only a value has.
    fn table_slot(&self, named: &NamedTable) -> Result<InputSlot> {
        if self.declares_what_only_a_value_has() {
            return Err(user_error!(
                "a Table input declares an identity, a domain, options or how it is edited"
            )
            .fix("remove them: a Table's widget is its type's"));
        }
        let mut contract = named.input_contract(self.id.clone())?;
        contract.used_when = self.used_when.clone();
        let dimension = Dimension::Two;
        let mut slot = InputSlot::new(contract)
            .with_label(self.label_in(dimension), self.description_in(dimension));
        slot.default_rows = (self.written_default.as_ref())
            .map(|written| TableRows::read(named, written.get(dimension)))
            .transpose()
            .context("reading its default rows")?;
        Ok(slot)
    }

    fn label_in(&self, dimension: Dimension) -> Option<String> {
        (self.label.as_ref()).map(|label| label.get(dimension).clone())
    }

    fn description_in(&self, dimension: Dimension) -> Option<String> {
        (self.description.as_ref()).map(|description| description.get(dimension).clone())
    }

    /// Its slot playing the inherited `role`: the role's own, under its id and its label, which a
    /// caller fills as any slot of that role. Its code reads it as the type it declares, which a
    /// value of the role's converts into keeping it: a render size as a `Size2D`. See
    /// `374-Render Size in Bricks.md`.
    fn inherited_slot(&self, role: &InheritedRole) -> Result<InputSlot> {
        if self.written_default.is_some()
            || self.widget.is_some()
            || self.declares_what_only_a_value_has()
        {
            return Err(user_error!(
                "it plays the {role} role, which its caller fills, but declares a default, a widget, an identity, a domain, options or how it is edited"
            )
            .fix("remove them: nobody edits it"));
        }
        let given = role.slot_type();
        let given = (given.single_value_type()).with_internal_context(|| {
            format!("the {role} role passes no single value, which no input declares")
        })?;
        let follows = self.declared_type.follows_dimension();
        for dimension in [Dimension::Two, Dimension::Three] {
            let read = self.slot_type(dimension)?;
            let keeps_it = *read.form() == Form::Value
                && given.subtype_reading(*read.value_type()) == Some(SubtypeReading::Kept);
            if !keeps_it {
                return Err(user_error!(
                    "it plays the {role} role, a {}, but declares a {}",
                    given.label(),
                    SlotType::Leaf(read)
                )
                .fix(format!("declare it a {}", given.label())));
            }
            if !follows {
                break;
            }
        }
        let mut slot = InputSlot::of_inherited_role(role.clone());
        slot.contract.id = self.id.clone();
        slot.fields = ByDimension::try_build(follows, |dimension| {
            Ok(InputFields {
                label: self.label_in(dimension),
                description: self.description_in(dimension),
                ..slot.fields(dimension).clone()
            })
        })?;
        Ok(slot)
    }

    /// Its slot: its leaf in each dimension where it follows the dimension, its default and
    /// identity held in their 3D form, its fields each dimension's (`InputSlot::fields`).
    fn slot_without_role(&self, read_by: Carrier, widget: Widget) -> Result<InputSlot> {
        let follows = self.declared_type.follows_dimension();
        let held_in = if follows {
            Dimension::Three
        } else {
            Dimension::Two
        };
        let slot_type = self.slot_type(held_in)?;
        match slot_type.form() {
            Form::Value => {}
            Form::Function { .. } => return self.function_slot(follows, read_by),
            Form::List => {
                return Err(unsupported_error!(
                    "a declared input of type {}",
                    SlotType::Leaf(slot_type)
                ));
            }
        }
        let leaves =
            ByDimension::try_build(follows, |dimension| self.value_leaf(dimension, read_by))?;
        let mut contract = InputSlotContract::of_leaves(self.id.clone(), leaves);
        contract.used_when = self.used_when.clone();
        let fields = ByDimension::try_build(follows, |dimension| {
            self.value_fields(&slot_type, dimension, widget)
        })?;
        // An Enum's dropdown lists its contract's options too; an Enum follows no dimension.
        let editing_spec = fields.get(Dimension::Two).editing_spec.clone();
        Ok(InputSlot {
            fields,
            ..InputSlot::new(contract).with_editing_spec(editing_spec)
        })
    }

    /// Its fields in `dimension`, its default and identity held as values of `slot_type`.
    fn value_fields(
        &self,
        slot_type: &LeafType,
        dimension: Dimension,
        widget: Widget,
    ) -> Result<InputFields> {
        let (default, editing_spec) = self.default_and_editing(slot_type, dimension, widget)?;
        let identity = self.identity_value(slot_type, &editing_spec, dimension)?;
        Ok(InputFields {
            label: self.label_in(dimension),
            description: self.description_in(dimension),
            default: Some(default),
            identity,
            editing_spec,
        })
    }

    /// What it starts at in `dimension`, held as a value of `slot_type`, and how it is edited.
    fn default_and_editing(
        &self,
        slot_type: &LeafType,
        dimension: Dimension,
        widget: Widget,
    ) -> Result<(Value, EditingSpec)> {
        let default = match self.default(dimension, widget)? {
            DeclaredDefault::Value(payload) => Some(payload),
            DeclaredDefault::None | DeclaredDefault::Function(_) => None,
        };
        match slot_type.value_type() {
            ValueType::Enum => {
                if self
                    .editing
                    .iter()
                    .any(|editing| !is_default_editing(editing))
                {
                    return Err(user_error!("an Enum declares how it is edited").fix(
                        "remove `editing`: an Enum is edited by the dropdown of its options",
                    ));
                }
                let options = self.enum_options()?;
                let default = Value::Enum(self.enum_default(default, &options)?);
                Ok((default, EditingSpec::of_options(options)))
            }
            value_type => Ok((
                self.default_value(*value_type, default)?,
                self.editing.get(dimension).clone(),
            )),
        }
    }

    /// Its identity in `dimension`, read as its default is (an Enum's, an option's id of
    /// `editing_spec`'s dropdown); the interface's verification refuses one outside its domain.
    fn identity_value(
        &self,
        slot_type: &LeafType,
        editing_spec: &EditingSpec,
        dimension: Dimension,
    ) -> Result<Option<Value>> {
        let Some(payload) = &self.identity else {
            return Ok(None);
        };
        let payload = payload.get(dimension);
        Ok(Some(match slot_type.value_type() {
            ValueType::Enum => {
                Value::Enum(self.enum_option(payload, "identity", editing_spec.options())?)
            }
            value_type => self
                .read_value(*value_type, payload)
                .context("reading its identity")?,
        }))
    }

    /// Its leaf in `dimension`, as a value: accepting what its code reads it as, where its
    /// ValueType has a choice, which the uniform write converts a value into (`write_encoded_bytes`);
    /// else what a value holds. Its domain is `dimension`'s.
    fn value_leaf(&self, dimension: Dimension, read_by: Carrier) -> Result<LeafInput> {
        let slot_type = self.slot_type(dimension)?;
        let declared = self.declared_encoding(dimension)?;
        let (encodings, code_encoding) =
            declared.accepted_and_code_encodings(&slot_type, || {
                let value_type = *slot_type.value_type();
                Encoding::of_cpu_value(value_type)
                    .ok_or_else(|| unsupported_error!("a declared input of {value_type:?}"))
            })?;
        // An Enum's are its dropdown's (`InputSlot::with_default`); any other ValueType's are
        // refused by the verification.
        let options = if slot_type.value_type() == &ValueType::Enum {
            Vec::new()
        } else {
            self.options.clone()
        };
        Ok(LeafInput {
            slot_type,
            encodings,
            storage: None,
            same_encoding_as: None,
            domain: (self.domain.as_ref()).map(|domain| *domain.get(dimension)),
            options,
            code_encoding: read_by_code(read_by, code_encoding),
            read_point: ReadPoint::ItsPoint,
        })
    }

    /// A function, an image or a shape: no default value, identity, domain, options nor editing,
    /// which only a value has. Its leaf in each dimension where it `follows` the dimension.
    fn function_slot(&self, follows: bool, read_by: Carrier) -> Result<InputSlot> {
        if self.declares_what_only_a_value_has() {
            return Err(user_error!(
                "an image or function input declares an identity, a domain, options or how it is edited"
            )
            .fix("remove them: an image or a function is wired in, never typed"));
        }
        let leaves = ByDimension::try_build(follows, |dimension| {
            let slot_type = self.slot_type(dimension)?;
            let declared = self.declared_encoding(dimension)?;
            let (encodings, code_encoding) = declared
                .accepted_and_code_encodings(&slot_type, || declared.shader_encoding(&slot_type))?;
            Ok(LeafInput {
                code_encoding: read_by_code(read_by, code_encoding),
                ..LeafInput::new(slot_type, encodings)
            })
        })?;
        let mut contract = InputSlotContract::of_leaves(self.id.clone(), leaves);
        contract.used_when = self.used_when.clone();
        let fields = ByDimension::try_build(follows, |dimension| {
            Ok(InputFields {
                label: self.label_in(dimension),
                description: self.description_in(dimension),
                ..InputFields::default()
            })
        })?;
        Ok(InputSlot {
            fields,
            ..InputSlot::new(contract)
        })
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
    /// `value_type` reads it (`Value::as_family_member`: a 3D one loses its z in 2D); a number
    /// written for a generic input, each component of what it is bound to.
    fn read_value(&self, value_type: ValueType, payload: &Json) -> Result<Value> {
        if self.is_bound_generic
            && let Some(number) = payload.as_f64()
            && let Some(splatted) = Value::splat(value_type, number)
        {
            return Ok(splatted);
        }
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
            (options.iter())
                .map(|option| format!("`{}`", option.as_string))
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

    /// Its options, each with the label the dropdown shows: those it lists, labelled by their ids
    /// in title case, as an input is (`ping_pong` shows "Ping Pong");
    /// for a `ColorSpace`, which lists none, the colour spaces, labelled by their names, in the
    /// order of `ColorSpaceId::iter` - the conversions of a colour in a space picked at runtime
    /// index them by their number (`CodeEncoding::possible_encodings`). A user error for a
    /// `ColorSpace` listing its own.
    fn declared_options(&self) -> Result<Vec<(OptionId, String)>> {
        let is_color_space = matches!(
            self.declared_type,
            DeclaredType::Value(DeclaredLeaf {
                value_type: DeclaredValueType::ColorSpace,
                ..
            })
        );
        if !is_color_space {
            return Ok((self.options.iter())
                .map(|option| (option.clone(), to_title_case(option.as_str())))
                .collect());
        }
        if !self.options.is_empty() {
            return Err(user_error!("a `ColorSpace` lists its options")
                .fix("remove `options`: its options are the colour spaces"));
        }
        ColorSpaceId::iter()
            .map(|space| {
                Ok((
                    OptionId::new(space.option_id())?,
                    space.display_name().to_owned(),
                ))
            })
            .collect()
    }

    /// Its options, numbered in order. A user error when one is listed twice: the dropdown would
    /// tell them apart by a suffix the file never wrote.
    pub fn enum_options(&self) -> Result<Vec<EnumOption>> {
        let options = self.declared_options()?;
        for (index, (option, _)) in options.iter().enumerate() {
            if options
                .iter()
                .take(index)
                .any(|(earlier, _)| earlier == option)
            {
                return Err(user_error!("the option `{option}` is listed twice")
                    .fix("remove one, or rename it"));
            }
        }
        Ok((options.into_iter().zip(0..))
            .map(|((option, shown_as), as_int)| EnumOption {
                as_int,
                as_string: option.as_str().to_owned(),
                shown_as: (shown_as != option.as_str()).then_some(shown_as),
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
    use crate::ColorSpace;
    use crate::EntryId;
    use crate::InputKind;
    use crate::prelude::{IntegerValue, NumberValue, Position2DValue, Vector2Value};

    #[test]
    fn a_default_is_read_as_its_kind_holds_it() {
        let declared = read(
            r#"[
                {"id": "strength", "type": {"value_type": "Number"}, "default": 9.81},
                {"id": "direction", "type": {"value_type": "Vector2"}, "default": [0, -1]},
                {"id": "gain", "type": {"value_type": "Number"}}
            ]"#,
        );
        let slots = declared_input_slots(&declared, Carrier::Data, &|_, _| Ok(None)).unwrap();
        assert_eq!(
            slots[0].fields(Dimension::Two).default,
            Some(Value::Number(NumberValue(9.81)))
        );
        assert_eq!(
            slots[1].fields(Dimension::Two).default,
            Some(Value::Vector2(Vector2Value(glam::DVec2::new(0., -1.))))
        );
        assert_eq!(
            slots[2].fields(Dimension::Two).default,
            Value::default_of_value_type(ValueType::Number)
        );
    }

    /// A particle rule reads its values as data but calls its functions: a scene placed into a
    /// function input is passed the arguments it is called with (report 2026-12-16-ecf183ba).
    #[test]
    fn a_function_is_read_by_code_where_values_are_data() {
        let declared = read(
            r#"[
                {"id": "color", "type": {"parameters": ["Percentage"], "returns": {"type": "Color", "space": "linear_srgb"}}},
                {"id": "strength", "type": {"value_type": "Number"}}
            ]"#,
        );
        let slots = declared_input_slots(&declared, Carrier::Data, &|_, _| Ok(None)).unwrap();
        let carriers = |slot: &InputSlot| -> Vec<Carrier> {
            slot.contract.leaves().map(LeafInput::carrier).collect()
        };
        assert_eq!(carriers(&slots[0]), [Carrier::Code]);
        assert_eq!(carriers(&slots[1]), [Carrier::Data]);
    }

    #[test]
    fn an_enum_defaults_to_its_named_option_or_its_first() {
        let declared = read(
            r#"[
                {"id": "named", "type": {"value_type": "Enum"}, "options": ["calm", "wild"], "default": "wild"},
                {"id": "first", "type": {"value_type": "Enum"}, "options": ["calm", "wild"]}
            ]"#,
        );
        let slots = declared_input_slots(&declared, Carrier::Data, &|_, _| Ok(None)).unwrap();
        let label = |slot: &InputSlot| match &slot.fields(Dimension::Two).default {
            Some(Value::Enum(value)) => value.as_str().map(str::to_owned),
            _ => None,
        };
        assert_eq!(label(&slots[0]).as_deref(), Some("wild"));
        assert_eq!(label(&slots[1]).as_deref(), Some("calm"));
    }

    #[test]
    fn two_inputs_playing_one_inherited_role_are_refused() {
        let size = r#"{"id": "size", "type": {"value_type": "Size2D"}, "role": "render_size"}"#;
        let extent = r#"{"id": "extent", "type": {"value_type": "Size2D"}, "role": "render_size"}"#;
        let slots = |json: &str| declared_input_slots(&read(json), Carrier::Code, &|_, _| Ok(None));
        assert!(slots(&format!("[{size}]")).is_ok());
        assert!(slots(&format!("[{size}, {extent}]")).is_err());
    }

    #[test]
    fn an_input_playing_an_inherited_role_declaring_a_default_is_refused() {
        let declared = read(
            r#"[{"id": "time", "type": {"value_type": "TimePoint"}, "role": "current_time", "default": 1}]"#,
        );
        assert!(declared_input_slots(&declared, Carrier::Code, &|_, _| Ok(None)).is_err());
    }

    #[test]
    fn a_duplicate_id_is_refused() {
        let declared = read(
            r#"[{"id": "gain", "type": {"value_type": "Number"}}, {"id": "gain", "type": {"value_type": "Integer"}}]"#,
        );
        assert!(declared_input_slots(&declared, Carrier::Data, &|_, _| Ok(None)).is_err());
    }

    #[test]
    fn an_enum_default_none_of_its_options_is_refused() {
        let declared = read(
            r#"[{"id": "mode", "type": {"value_type": "Enum"}, "options": ["calm", "wild"], "default": "wlid"}]"#,
        );
        assert!(declared_input_slots(&declared, Carrier::Data, &|_, _| Ok(None)).is_err());
    }

    #[test]
    fn an_enum_listing_an_option_twice_is_refused() {
        let declared = read(
            r#"[{"id": "mode", "type": {"value_type": "Enum"}, "options": ["calm", "wild", "calm"]}]"#,
        );
        assert!(declared_input_slots(&declared, Carrier::Data, &|_, _| Ok(None)).is_err());
    }

    #[test]
    fn an_enum_declaring_its_editing_is_refused() {
        let declared = read(
            r#"[{"id": "mode", "type": {"value_type": "Enum"}, "options": ["calm"], "editing": {"step": 2}}]"#,
        );
        assert!(declared_input_slots(&declared, Carrier::Data, &|_, _| Ok(None)).is_err());
    }

    #[test]
    fn a_default_of_another_kind_is_refused() {
        let declared =
            read(r#"[{"id": "gain", "type": {"value_type": "Number"}, "default": "loud"}]"#);
        assert!(declared_input_slots(&declared, Carrier::Data, &|_, _| Ok(None)).is_err());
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
                {"id": "picture", "type": {"parameters": ["Position2D"],
                 "returns": {"type": "Color", "space": "linear_srgb", "alpha": "Straight"}}},
                {"id": "opaque", "type": {"parameters": ["Position2D"], "returns": {"type": "Color", "space": "linear_srgb"}}}
            ]"#,
        );
        let slots = declared_input_slots(&declared, Carrier::Data, &|_, _| Ok(None)).unwrap();
        let alpha = |slot: &InputSlot| {
            let accepted = slot
                .contract
                .leaf()
                .unwrap()
                .encodings
                .listed(&ValueType::Color);
            match accepted.unwrap().as_ref() {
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
        let slots = declared_input_slots(&declared, Carrier::Data, &|_, _| Ok(None)).unwrap();
        assert_eq!(
            slots[0]
                .fitted_if_outside(&Value::Number(NumberValue(3.0)), Dimension::Two)
                .unwrap(),
            Some(Value::Number(NumberValue(1.0)))
        );
        assert_eq!(
            slots[0]
                .fitted_if_outside(&Value::Number(NumberValue(0.5)), Dimension::Two)
                .unwrap(),
            None
        );
        assert_eq!(
            slots[1]
                .fitted_if_outside(&Value::Integer(IntegerValue(-4)), Dimension::Two)
                .unwrap(),
            Some(Value::Integer(IntegerValue(1)))
        );
    }

    #[test]
    fn a_default_outside_its_domain_or_a_domain_with_no_value_of_the_kind_is_refused() {
        let slots = |json: &str| declared_input_slots(&read(json), Carrier::Data, &|_, _| Ok(None));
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
        let identity = |json: &str| {
            declared_input_slots(&read(json), Carrier::Data, &|_, _| Ok(None))
                .map(|slots| slots[0].fields(Dimension::Two).identity.clone())
        };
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
            r#"[{"id": "picture", "type": {"parameters": ["Position2D"], "returns": {"type": "Color", "space": "srgb"}}, "default": 1}]"#,
        );
        assert!(declared_input_slots(&declared, Carrier::Data, &|_, _| Ok(None)).is_err());
    }

    /// A function of any ValueType a shader holds is declared as an image is.
    #[test]
    fn a_shape_is_read_as_a_32_bit_distance() {
        let declared = read(
            r#"[{"id": "shape", "type": {"parameters": ["Position2D"], "returns": "SignedDistance"}}]"#,
        );
        let slots = declared_input_slots(&declared, Carrier::Data, &|_, _| Ok(None)).unwrap();
        assert_eq!(accepted(&slots[0]), Encoding::SignedDistance);
    }

    fn accepted(slot: &InputSlot) -> Encoding {
        let leaf = slot.contract.leaf().unwrap();
        let value_type = leaf.slot_type.value_type();
        leaf.encodings.listed(value_type).unwrap()[0]
    }

    /// Its code reads a colour in the space and with the alpha it declares, whatever a value
    /// holds.
    #[test]
    fn a_colour_is_read_with_its_declared_space_and_alpha() {
        let declared = read(
            r#"[{"id": "tint", "type": {"value_type": "Color", "with_alpha": true}, "space": "oklch", "alpha": "Premultiplied"}]"#,
        );
        let slots = declared_input_slots(&declared, Carrier::Data, &|_, _| Ok(None)).unwrap();
        assert_eq!(
            accepted(&slots[0]),
            Encoding::Color {
                space: ColorSpace::OkLCh,
                alpha: AlphaEncoding::Premultiplied,
            }
        );
    }

    #[test]
    fn a_colour_or_an_angle_declaring_no_encoding_is_refused() {
        for undeclared in [
            r#"[{"id": "tint", "type": {"value_type": "Color", "with_alpha": true}}]"#,
            r#"[{"id": "tint", "type": {"value_type": "Color", "with_alpha": true}, "space": "srgb"}]"#,
            r#"[{"id": "turn", "type": {"value_type": "Angle"}}]"#,
            r#"[{"id": "picture", "type": {"parameters": ["Position2D"], "returns": "Color"}}]"#,
        ] {
            assert!(
                declared_input_slots(&read(undeclared), Carrier::Data, &|_, _| Ok(None)).is_err(),
                "{undeclared}"
            );
        }
    }

    #[test]
    fn a_part_its_kind_has_not_is_refused() {
        for misplaced in [
            r#"[{"id": "gain", "type": "Number", "unit": "Degrees"}]"#,
            r#"[{"id": "turn", "type": {"value_type": "Angle"}, "unit": "Turns", "space": "srgb"}]"#,
            r#"[{"id": "picture", "type": {"parameters": ["Position2D"], "returns": "Color"}, "space": "srgb"}]"#,
        ] {
            assert!(
                declared_input_slots(&read(misplaced), Carrier::Data, &|_, _| Ok(None)).is_err(),
                "{misplaced}"
            );
        }
    }

    /// A colour declaring the alpha its code reads has one.
    #[test]
    fn a_colour_declaring_an_alpha_has_one() {
        let declared =
            read(r#"[{"id": "tint", "type": "Color", "space": "srgb", "alpha": "Straight"}]"#);
        let slots = declared_input_slots(&declared, Carrier::Data, &|_, _| Ok(None)).unwrap();
        let leaf = slots[0].contract.leaf().unwrap();
        assert!(leaf.slot_type.wrappers().with_alpha);
    }

    #[test]
    fn a_role_is_read_by_its_name_and_only_an_input_part() {
        let declared = read(r#"[{"id": "x", "type": "Number", "role": "modifier.input"}]"#);
        let slots = declared_input_slots(&declared, Carrier::Data, &|_, _| Ok(None)).unwrap();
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
            accepted(&declared_input_slots(&declared, Carrier::Data, &|_, _| Ok(None)).unwrap()[0]),
            Encoding::Angle {
                unit: AngleUnit::Degrees
            }
        );
    }

    /// The function standing in for `leaf`, in these tests: a colour's, `coollab::Checkerboard`.
    fn colour_stand_in(_: Option<&Role>, leaf: &LeafType) -> Result<Option<LibraryEntryId>> {
        Ok((*leaf.value_type() == ValueType::Color)
            .then(|| LibraryEntryId::coollab(EntryId::new("Checkerboard").unwrap())))
    }

    /// A picker declaring no default places its type's stand-in, and keeps its widget; one whose
    /// type none stands in for is refused, a value widget placing nothing.
    #[test]
    fn a_picker_without_a_default_places_its_type_stand_in() {
        let declared = read(
            r#"[
                {"id": "tint", "type": "Color", "space": "srgb", "role": "modifier.input"},
                {"id": "x", "type": "Number", "role": "transition.progress"}
            ]"#,
        );
        let slots = declared_input_slots(&declared, Carrier::Data, &colour_stand_in).unwrap();
        let named = slots[0].default_entry().map(ToString::to_string);
        assert_eq!(named.as_deref(), Some("coollab::Checkerboard"));
        assert_eq!(slots[0].widget, Widget::Function);
        assert_eq!(slots[1].default_function, None);
        assert_eq!(slots[1].widget, Widget::Value);
        let easing = read(r#"[{"id": "easing", "type": "Number", "widget": "function"}]"#);
        assert!(declared_input_slots(&easing, Carrier::Data, &colour_stand_in).is_err());
    }

    /// A picker's default names the entry it places, a value widget's is a value: a function
    /// input's and a colour subject's are pickers, a transition's progress a value widget, and
    /// `widget: "value"` makes a colour subject's default a value, an object of its channels.
    #[test]
    fn a_default_is_read_as_its_widget_says() {
        let declared = read(
            r#"[
                {"id": "shape", "type": {"parameters": ["Position2D"], "returns": "SignedDistance"}, "default": "coollab::Disk"},
                {"id": "tint", "type": "Color", "space": "srgb", "role": "modifier.input", "default": "user::Gradient"},
                {"id": "x", "type": "Number", "role": "transition.progress", "default": 0.25},
                {"id": "from", "type": "Color", "space": "srgb", "alpha": "Straight", "role": "transition.from", "widget": "value", "default": {"r": 1, "g": 0, "b": 0, "a": 1}}
            ]"#,
        );
        let slots = declared_input_slots(&declared, Carrier::Data, &colour_stand_in).unwrap();
        let named = |slot: &InputSlot| slot.default_entry().map(ToString::to_string);
        assert_eq!(named(&slots[0]).as_deref(), Some("coollab::Disk"));
        assert_eq!(named(&slots[1]).as_deref(), Some("user::Gradient"));
        assert_eq!(named(&slots[2]), None);
        assert_eq!(
            slots[2].fields(Dimension::Two).default,
            Some(Value::Number(NumberValue(0.25)))
        );
        assert_eq!(named(&slots[3]), None);
        assert!(slots[3].fields(Dimension::Two).default.is_some());
        let unnamed = read(
            r#"[{"id": "shape", "type": {"parameters": ["Position2D"], "returns": "SignedDistance"}, "default": 1}]"#,
        );
        assert!(declared_input_slots(&unnamed, Carrier::Data, &|_, _| Ok(None)).is_err());
    }

    /// A subject's widget is a picker only where a function stands in for its type; any input's
    /// is what it writes, a function input never a value widget.
    #[test]
    fn a_widget_is_a_picker_for_a_subject_a_function_stands_in_for() {
        let declared = read(
            r#"[
                {"id": "tint", "type": "Color", "space": "srgb", "role": "modifier.input"},
                {"id": "x", "type": "Number", "role": "modifier.input"},
                {"id": "progress", "type": "Color", "space": "srgb", "role": "transition.progress"},
                {"id": "easing", "type": "Number", "widget": "function"},
                {"id": "under", "type": "Color", "space": "srgb", "role": "blend.under", "widget": "value"}
            ]"#,
        );
        let widgets: Vec<Widget> = (declared.iter())
            .map(|input| input.widget(&colour_stand_in).unwrap().0)
            .collect();
        assert_eq!(
            widgets,
            [
                Widget::Function,
                Widget::Value,
                Widget::Value,
                Widget::Function,
                Widget::Value
            ]
        );
        let shape_as_a_value = read(
            r#"[{"id": "shape", "type": {"parameters": ["Position2D"], "returns": "SignedDistance"}, "widget": "value"}]"#,
        );
        assert!(shape_as_a_value[0].widget(&|_, _| Ok(None)).is_err());
    }

    /// A default function may set a function input of its own to a function of its own, nested
    /// as deep as written; its other inputs keep their values as written.
    #[test]
    fn a_default_function_nests_the_defaults_of_its_function_inputs() {
        let declared = read(
            r#"[{"id": "sprite", "type": {"parameters": ["Position2D"], "returns": "Opacity"}, "default": {
                "function": "coollab::Soft Shape",
                "inputs": {"align": "inside", "shape": {"function": "coollab::Particle Shape"}}
            }}]"#,
        );
        let slots = declared_input_slots(&declared, Carrier::Data, &|_, _| Ok(None)).unwrap();
        let default = slots[0].default_function.as_ref().unwrap();
        assert_eq!(default.entry.to_string(), "coollab::Soft Shape");
        assert_eq!(
            default.inputs[&SlotId::new("align").unwrap()],
            DefaultInput::Value(serde_json::json!("inside"))
        );
        let DefaultInput::Function(shape) = &default.inputs[&SlotId::new("shape").unwrap()] else {
            panic!("the shape is set to no function");
        };
        assert_eq!(shape.entry.to_string(), "coollab::Particle Shape");
        let entries: Vec<String> = default.entries().map(ToString::to_string).collect();
        assert_eq!(entries, ["coollab::Soft Shape", "coollab::Particle Shape"]);
    }

    /// A value a default function sets on an Enum names its option by its id, as the Enum's own
    /// default does; an id none of its options has is refused.
    #[test]
    fn a_value_set_on_an_enum_names_its_option() {
        let declared =
            read(r#"[{"id": "align", "type": "Enum", "options": ["centered", "inside"]}]"#);
        let align = &declared_input_slots(&declared, Carrier::Data, &|_, _| Ok(None)).unwrap()[0];
        let Value::Enum(inside) = align
            .value_from_written(&serde_json::json!("inside"))
            .unwrap()
        else {
            panic!("an Enum set to no Enum");
        };
        assert_eq!(inside.as_int(), Some(1));
        assert!(
            align
                .value_from_written(&serde_json::json!("outside"))
                .is_err()
        );
    }

    /// A ValueType named without its dimension is each dimension's own, its default held in its
    /// 3D form, a direction's frame a 3D one's only; a default of neither length is refused.
    #[test]
    fn a_family_follows_the_dimension() {
        let declared = read(
            r#"[{"id": "toward", "type": "Direction", "default": [0, -1], "frame": "World"}]"#,
        );
        let slots = declared_input_slots(&declared, Carrier::Data, &|_, _| Ok(None)).unwrap();
        let toward = &slots[0];
        assert!(toward.contract.follows_dimension());
        let held = toward.fields(Dimension::Two).default.as_ref().unwrap();
        assert_eq!(held.float_components().unwrap(), [0.0, -1.0, 0.0]);
        let in_two = toward.contract.leaf_in(Dimension::Two).unwrap();
        assert_eq!(*in_two.slot_type.value_type(), ValueType::Direction2D);
        let projected = held.as_family_member(ValueType::Direction2D).unwrap();
        assert_eq!(projected.float_components().unwrap(), [0.0, -1.0]);
        let unframed = read(r#"[{"id": "toward", "type": "Direction", "default": [0, -1]}]"#);
        assert!(
            declared_input_slots(&unframed, Carrier::Data, &|_, _| Ok(None)).is_err(),
            "read in 3D in no frame"
        );
        let long = read(r#"[{"id": "toward", "type": "Vector", "default": [0, 0, 0, 1]}]"#);
        assert!(declared_input_slots(&long, Carrier::Data, &|_, _| Ok(None)).is_err());
        let position = read(r#"[{"id": "center", "type": "Position"}]"#);
        assert!(declared_input_slots(&position, Carrier::Data, &|_, _| Ok(None)).is_ok());
    }

    /// A 3D default keeps its z while its input is placed in 2D; an input naming no family
    /// follows no dimension.
    #[test]
    fn a_dimension_generic_input_holds_its_3d_default() {
        let declared = read(
            r#"[{"id": "offset", "type": "Displacement", "default": [1, 2, 3]}, {"id": "size", "type": "Number"}]"#,
        );
        let slots = declared_input_slots(&declared, Carrier::Data, &|_, _| Ok(None)).unwrap();
        let offset = &slots[0];
        assert!(offset.contract.follows_dimension());
        assert_eq!(
            (offset.fields(Dimension::Two).default.as_ref())
                .unwrap()
                .float_components()
                .unwrap(),
            [1.0, 2.0, 3.0]
        );
        assert!(!slots[1].contract.follows_dimension());
        let mixed =
            r#"[{"id": "field", "type": {"parameters": ["Position"], "returns": "Vector2"}}]"#;
        assert!(serde_json::from_str::<Vec<DeclaredInput>>(mixed).is_err());
    }

    /// A field written per dimension is each dimension's: the default held in its 3D form, the
    /// label and the editing of the dimension a placement shows.
    #[test]
    fn a_field_per_dimension_is_read_in_its_dimension() {
        let declared = read(
            r#"[{"id": "pull", "type": "Vector", "label": {"2d": "Down", "3d": "Below"},
                "default": {"2d": [0, -1], "3d": [0, 0, -1]},
                "editing": {"2d": {"soft_range": {"min": -1, "max": 1}},
                            "3d": {"soft_range": {"min": -2, "max": 2}}}}]"#,
        );
        let slot = &declared_input_slots(&declared, Carrier::Data, &|_, _| Ok(None)).unwrap()[0];
        let in_two = slot.in_dimension(Dimension::Two).unwrap();
        let in_three = slot.in_dimension(Dimension::Three).unwrap();
        let components = |slot: &InputSlot| {
            slot.fields(Dimension::Two)
                .default
                .as_ref()?
                .float_components()
                .map(Vec::from)
        };
        assert_eq!(components(&in_two).unwrap(), [0.0, -1.0]);
        assert_eq!(components(&in_three).unwrap(), [0.0, 0.0, -1.0]);
        assert_eq!(in_two.label(Dimension::Two), "Down");
        assert_eq!(in_three.label(Dimension::Three), "Below");
        assert_ne!(
            in_two.fields(Dimension::Two).editing_spec,
            in_three.fields(Dimension::Three).editing_spec
        );
    }

    /// A field written per dimension names both, on an input following the dimension, and a
    /// default function is one for both; an object of other keys is one value.
    #[test]
    fn a_field_per_dimension_is_refused_where_it_cannot_differ() {
        let missing = r#"[{"id": "pull", "type": "Vector", "default": {"2d": [0, -1]}}]"#;
        assert!(serde_json::from_str::<Vec<DeclaredInput>>(missing).is_err());
        let same_in_both =
            read(r#"[{"id": "size", "type": "Number", "default": {"2d": 1, "3d": 2}}]"#);
        assert!(declared_input_slots(&same_in_both, Carrier::Data, &|_, _| Ok(None)).is_err());
        let function = read(
            r#"[{"id": "field", "type": {"parameters": ["Position"], "returns": "Vector"},
                "default": {"2d": "coollab::Disk", "3d": "coollab::Sphere"}}]"#,
        );
        assert!(declared_input_slots(&function, Carrier::Data, &|_, _| Ok(None)).is_err());
        let one_editing = read(
            r#"[{"id": "pull", "type": "Vector", "editing": {"soft_range": {"min": 0, "max": 2}}}]"#,
        );
        let slot = &declared_input_slots(&one_editing, Carrier::Data, &|_, _| Ok(None)).unwrap()[0];
        assert_eq!(
            slot.fields(Dimension::Two).editing_spec,
            slot.fields(Dimension::Three).editing_spec
        );
        let mixed = read(
            r#"[{"id": "tint", "type": "Vector", "role": "modifier.input",
                "default": {"2d": [0, 1], "3d": "coollab::Disk"}}]"#,
        );
        assert!(declared_input_slots(&mixed, Carrier::Data, &|_, _| Ok(None)).is_err());
    }

    /// `T` reads as a generic parameter, bound to an angle in degrees a value of it read in
    /// degrees; one declaring an encoding beside it is refused.
    #[test]
    fn a_generic_input_is_read_once_bound() {
        let declared = &read(r#"[{"id": "a", "type": "T"}]"#)[0];
        assert!(declared.declared_type.generic().is_some());
        assert!(
            declared_input_slots(std::slice::from_ref(declared), Carrier::Data, &|_, _| Ok(
                None
            ))
            .is_err()
        );
        let degrees = Encoding::Angle {
            unit: AngleUnit::Degrees,
        };
        let as_angle = declared.bound(|_| Ok(degrees)).unwrap();
        assert_eq!(as_angle.shader_encoding(Dimension::Two).unwrap(), degrees);
        let with_unit = &read(r#"[{"id": "a", "type": "T", "unit": "Degrees"}]"#)[0];
        assert!(with_unit.bound(|_| Ok(degrees)).is_err());
    }

    /// A number written for a generic input - Multiply's `b: 1` - is each component of a vector it
    /// is bound to, as WGSL's `vec2(1.0)` is, edited as a value though a function stands in for a
    /// subject of that vector.
    #[test]
    fn a_number_written_for_a_generic_input_splats_once_bound_to_a_vector() {
        let declared = &read(
            r#"[{"id": "b", "type": "T", "role": "blend.under", "default": 1, "identity": 1}]"#,
        )[0];
        let bound = declared.bound(|_| Ok(Encoding::Position2D)).unwrap();
        let stand_in = |_: Option<&Role>, _: &LeafType| Ok(Some("coollab::Disk".parse()?));
        let slots = declared_input_slots(&[bound], Carrier::Code, &stand_in).unwrap();
        let ones = Value::Position2D(Position2DValue(glam::DVec2::ONE));
        let fields = slots[0].fields(Dimension::Two);
        assert_eq!(fields.default, Some(ones.clone()));
        assert_eq!(fields.identity, Some(ones));
        // Only a generic input's: a Position2D's own default is written as one.
        let own = read(r#"[{"id": "b", "type": "Position2D", "default": 1}]"#);
        assert!(declared_input_slots(&own, Carrier::Code, &|_, _| Ok(None)).is_err());
    }

    /// A `unit` is read on the declared ValueType's own axis: `Radiance` in nits, an angle in
    /// turns; one of another axis, or on a ValueType measured in none, is refused.
    #[test]
    fn a_unit_is_read_on_its_value_types_own_axis() {
        let chosen = |json: &str| {
            let input = &read(json)[0];
            let leaf = input
                .declared_type
                .leaf_type(&input.encoding, Dimension::Two)?;
            input.encoding.chosen_shader_encoding(&leaf)
        };
        assert_eq!(
            chosen(r#"[{"id": "light", "type": "Radiance", "unit": "Nits"}]"#).unwrap(),
            Some(Encoding::Radiance {
                unit: RadianceUnit::Nits,
                alpha: AlphaEncoding::Opaque
            })
        );
        assert_eq!(
            chosen(r#"[{"id": "turn", "type": "Angle", "unit": "Turns"}]"#).unwrap(),
            Some(Encoding::Angle {
                unit: AngleUnit::Turns
            })
        );
        for refused in [
            r#"[{"id": "light", "type": "Radiance", "unit": "Degrees"}]"#,
            r#"[{"id": "turn", "type": "Angle", "unit": "Nits"}]"#,
            r#"[{"id": "size", "type": "Number", "unit": "Radians"}]"#,
            r#"[{"id": "since", "type": "Duration", "unit": "Nanoseconds"}]"#,
        ] {
            assert!(chosen(refused).is_err(), "{refused}");
        }
    }

    /// A misspelt key is refused, among the encoding's keys as among the input's own.
    #[test]
    fn a_misspelt_key_is_refused() {
        for misspelt in [
            r#"[{"id": "tint", "type": "Color", "tranfser": "Srgb"}]"#,
            r#"[{"id": "tint", "type": "Color", "space": "srgb", "labl": "Tint"}]"#,
            r#"[{"id": "tint", "type": "Color", "space": "srgb", "aplha": "Straight"}]"#,
        ] {
            assert!(
                serde_json::from_str::<Vec<DeclaredInput>>(misspelt).is_err(),
                "{misspelt}"
            );
        }
    }

    /// A `ColorSpace` lists the colour spaces, in the order the conversions of a colour in its space
    /// index them by, and a colour naming it as its space is read in it at runtime, premultiplied.
    #[test]
    fn a_colour_s_space_may_be_an_input_s() {
        let declared = read(
            r#"[
                {"id": "space", "type": "ColorSpace", "default": "oklab"},
                {"id": "a", "type": "Color", "space": {"input": "space"}, "alpha": "Premultiplied"}
            ]"#,
        );
        let slots = declared_input_slots(&declared, Carrier::Data, &|_, _| Ok(None)).unwrap();
        let options: Vec<String> = (declared[0].enum_options().unwrap().into_iter())
            .map(|option| option.as_string)
            .collect();
        let expected: Vec<&str> = ColorSpaceId::iter().map(ColorSpaceId::option_id).collect();
        assert_eq!(options, expected);
        let Some(Value::Enum(default)) = &slots[0].fields(Dimension::Two).default else {
            panic!("an Enum's default");
        };
        assert_eq!(default.as_str(), Some("oklab"));
        let leaf = slots[1].contract.leaf().unwrap().clone();
        assert_eq!(
            leaf.encodings,
            AcceptedEncodings::Color(ColorAccepts::in_space_of(
                SlotId::new("space").unwrap(),
                AlphaEncoding::Premultiplied
            ))
        );
        let read_by_code =
            declared_input_slots(&declared, Carrier::Code, &|_, _| Ok(None)).unwrap();
        assert_eq!(
            read_by_code[1].contract.leaf().unwrap().code_encoding,
            Some(CodeEncoding::ColorSpaceAtRuntime {
                alpha: AlphaEncoding::Premultiplied
            })
        );
    }

    #[test]
    fn a_colour_in_a_space_chosen_at_runtime_is_never_straight() {
        let declared = read(
            r#"[
                {"id": "space", "type": "ColorSpace"},
                {"id": "a", "type": "Color", "space": {"input": "space"}, "alpha": "Straight"}
            ]"#,
        );
        assert!(declared_input_slots(&declared, Carrier::Data, &|_, _| Ok(None)).is_err());
    }

    /// A `ColorSpace`'s options are the colour spaces.
    #[test]
    fn a_color_space_input_lists_no_options() {
        let listing = read(r#"[{"id": "space", "type": "ColorSpace", "options": ["oklab"]}]"#);
        assert!(declared_input_slots(&listing, Carrier::Data, &|_, _| Ok(None)).is_err());
    }

    fn read(json: &str) -> Vec<DeclaredInput> {
        serde_json::from_str(json).unwrap()
    }
}
