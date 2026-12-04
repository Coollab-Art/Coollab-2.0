//! An input as a file declares it, by hand: one object of an ordered array, keyed by its `id`.

use crate::prelude::{EnumOption, EnumValue, Value};
use crate::{
    Accepts, AlphaEncoding, AngleUnit, ArchetypePart, ColorRange, ColorSpace, ColorStorage,
    Condition, CoordinateSpace, DeclaredType, DirectionStorage, Domain, EditingSpec, Encoding,
    FloatWidth, Form, InputSlot, InputSlotContract, Interface, LeafType, OptionId, Role, Side,
    SlotId, SlotType, TimeEncoding, ValueType,
};
use serde::{Deserialize, Serialize};
use utils::{OptionExt, Result, ResultExt, unsupported_error, user_error};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeclaredInput {
    pub id: SlotId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(rename = "type")]
    pub declared_type: DeclaredType,
    /// The archetype part it plays, written by its name (`modifier.input`).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "crate::archetype_part_by_name"
    )]
    pub role: Option<ArchetypePart>,
    /// The value as its ValueType holds it, without the ValueType around it (`9.81` for a Number,
    /// `[0, 1]` for a Vector2, an option's id for an Enum); its ValueType's default when absent, an
    /// Enum's first option.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<serde_json::Value>,
    /// The value at which it leaves what it acts on unchanged, written as `default` is
    /// (`InputSlot::identity`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<Domain>,
    /// An Enum's options, as the slot's contract lists them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<OptionId>,
    /// Refused on an Enum, whose editing is always the dropdown of its options.
    #[serde(default, skip_serializing_if = "is_default_editing")]
    pub editing: EditingSpec,
    /// When it is used, read from another input's value; always when absent, unless the file
    /// kind derives it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_when: Option<Condition>,
    /// The space its code reads a colour or a 3D direction in ([`DeclaredEncoding`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<DeclaredSpace>,
    /// The alpha its code reads a colour with alpha in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha: Option<AlphaEncoding>,
    /// The unit its code reads an angle or a 2D rotation in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<AngleUnit>,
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
            ValueType::Radiance | ValueType::Position3D => {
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
            None => {
                let value_type = *slot_type.value_type();
                Encoding::of_shader_value(value_type)
                    .ok_or_else(|| unsupported_error!("a {value_type:?} read by a shader"))
            }
        }
    }
}

/// The inputs `declared` declares, in order, verified as an interface's are (unique ids, options
/// only on an Enum, a domain within its ValueType's), their conditions aside: one may name an input
/// the file kind adds (a particle rule's `drive_color`), so the interface built of them verifies
/// those.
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
    /// The 32-bit encoding its code reads it in ([`DeclaredEncoding::shader_encoding`]).
    pub fn shader_encoding(&self) -> Result<Encoding> {
        self.encoding()?.shader_encoding(&self.slot_type()?)
    }

    /// Its type, a colour declaring an alpha having one.
    pub fn slot_type(&self) -> Result<LeafType> {
        self.declared_type.leaf_type(&self.encoding()?)
    }

    /// What it declares of its encoding: beside its type for a single value, inside what a
    /// function returns for a function.
    fn encoding(&self) -> Result<DeclaredEncoding> {
        self.declared_type.encoding(DeclaredEncoding {
            space: self.space,
            alpha: self.alpha,
            unit: self.unit,
        })
    }

    fn slot(&self) -> Result<InputSlot> {
        let mut slot = self.unplayed_slot()?;
        if let Some(part) = self.role {
            if part.side() != Side::Input {
                return Err(user_error!("an input plays `{part}`, an output's part")
                    .fix("give it the part of an input, or none"));
            }
            slot.contract = slot.contract.with_role(Role::Archetype(part));
        }
        Ok(slot)
    }

    fn unplayed_slot(&self) -> Result<InputSlot> {
        let slot_type = self.slot_type()?;
        match slot_type.form() {
            Form::Value => {}
            Form::Function { .. } => return self.function_slot(slot_type),
            Form::List => {
                return Err(unsupported_error!(
                    "a declared input of type {}",
                    SlotType::Leaf(slot_type)
                ));
            }
        }
        // What its code reads it as, where its ValueType has a choice, which the uniform write
        // converts a value into (`write_ubo_bytes`); else what a value holds.
        let accepted = match self.encoding()?.chosen_shader_encoding(&slot_type)? {
            Some(declared) => declared,
            None => {
                let value_type = *slot_type.value_type();
                Encoding::of_cpu_value(value_type)
                    .ok_or_else(|| unsupported_error!("a declared input of {value_type:?}"))?
            }
        };
        let mut contract =
            InputSlotContract::new(self.id.clone(), slot_type.clone(), Accepts::only(accepted));
        if let Some(leaf) = contract.leaf_mut() {
            leaf.domain = self.domain;
            // An Enum's are its dropdown's (`InputSlot::with_default`); any other ValueType's are
            // refused by the verification.
            if slot_type.value_type() != &ValueType::Enum {
                leaf.options = self.options.clone();
            }
        }
        contract.used_when = self.used_when.clone();
        let (default, editing_spec) = match slot_type.value_type() {
            ValueType::Enum => {
                if !is_default_editing(&self.editing) {
                    return Err(user_error!("an Enum declares how it is edited").fix(
                        "remove `editing`: an Enum is edited by the dropdown of its options",
                    ));
                }
                let options = self.enum_options()?;
                let default = Value::Enum(self.enum_default(&options)?);
                (default, EditingSpec::of_options(options))
            }
            value_type => (self.default_value(*value_type)?, self.editing.clone()),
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
            value_type => {
                Value::from_payload(*value_type, payload).context("reading its identity")?
            }
        }))
    }

    /// A function, an image or a shape: no default, domain, options nor editing, which only a
    /// value has. A file kind reading a default function takes it out of the declaration first.
    fn function_slot(&self, slot_type: LeafType) -> Result<InputSlot> {
        if self.default.is_some()
            || self.identity.is_some()
            || self.domain.is_some()
            || !self.options.is_empty()
            || !is_default_editing(&self.editing)
        {
            return Err(user_error!(
                "an image or function input declares a default value, an identity, a domain, options or how it is edited"
            )
            .fix("remove them: an image or a function is wired in, never typed"));
        }
        // TODO(Particles) an image accepted in every storage a sampled texture holds in its
        // declared space and alpha, rather than converted into 32-bit floats.
        let accepted = self.encoding()?.shader_encoding(&slot_type)?;
        let mut contract =
            InputSlotContract::new(self.id.clone(), slot_type, Accepts::only(accepted));
        contract.used_when = self.used_when.clone();
        let mut slot = InputSlot::new(contract);
        slot.label = self.label.clone();
        slot.description = self.description.clone();
        Ok(slot)
    }

    fn default_value(&self, value_type: ValueType) -> Result<Value> {
        match &self.default {
            Some(payload) => {
                Value::from_payload(value_type, payload).context("reading its default")
            }
            None => Value::default_of_value_type(value_type)
                .with_internal_context(|| format!("a {value_type:?} has no default of its kind")),
        }
    }

    fn enum_default(&self, options: &[EnumOption]) -> Result<EnumValue> {
        match &self.default {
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
    use crate::prelude::{IntegerValue, NumberValue, Vector2Value};

    #[test]
    fn a_declaration_array_round_trips() {
        let declared = read(
            r#"[
                {"id": "strength", "label": "Strength", "type": {"value_type": "Number"}, "default": 9.81},
                {"id": "mode", "type": {"value_type": "Enum"}, "options": ["calm", "wild"], "default": "wild"}
            ]"#,
        );
        let written = serde_json::to_string(&declared).unwrap();
        assert_eq!(read(&written), declared);
    }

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
        assert!(slots[0].contract.plays_an_input_part());
        let output_part = read(r#"[{"id": "x", "type": "Number", "role": "modifier.output"}]"#);
        assert!(declared_input_slots(&output_part).is_err());
        let unknown = r#"[{"id": "x", "type": "Number", "role": "modifier"}]"#;
        assert!(serde_json::from_str::<Vec<DeclaredInput>>(unknown).is_err());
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

    fn read(json: &str) -> Vec<DeclaredInput> {
        serde_json::from_str(json).unwrap()
    }
}
