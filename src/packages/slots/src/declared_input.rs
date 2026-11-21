//! An input as a file declares it: one object of an ordered array, keyed by its `id`. Read by the
//! file kinds whose inputs are written by hand (a particle rule's json5 block).

use crate::prelude::{EnumOption, EnumValue, Value};
use crate::{
    Accepts, Domain, EditingSpec, InputSlot, InputSlotContract, Interface, OptionId, Shape,
    SimpleType, SlotId, TypeKind,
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
    pub slot_type: SimpleType,
    /// The value as its kind holds it, without the kind around it (`9.81` for a Number, `[0, 1]`
    /// for a Vector2, an option's id for an Enum); its kind's default when absent, an Enum's
    /// first option.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<Domain>,
    /// An Enum's options, as the slot's contract lists them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<OptionId>,
    /// An Enum's is the dropdown of its options.
    #[serde(default, skip_serializing_if = "is_default_editing")]
    pub editing: EditingSpec,
}

/// The inputs `declared` declares, in order, verified as an interface's are (unique ids, options
/// only on an Enum, a domain within its kind's).
pub fn declared_input_slots(declared: &[DeclaredInput]) -> Result<Vec<InputSlot>> {
    let inputs = declared
        .iter()
        .map(|input| {
            input
                .slot()
                .with_context(|| format!("in input `{}`", input.id))
        })
        .collect::<Result<Vec<_>>>()?;
    let interface = Interface {
        inputs,
        outputs: Vec::new(),
        functions: Vec::new(),
    };
    interface.verify()?;
    Ok(interface.inputs)
}

impl DeclaredInput {
    fn slot(&self) -> Result<InputSlot> {
        if self.slot_type.shape() != Shape::Single {
            return Err(unsupported_error!(
                "a declared input of shape {:?}",
                self.slot_type.shape()
            ));
        }
        let mut contract = InputSlotContract::new(
            self.id.clone(),
            self.slot_type.clone(),
            Accepts::only(self.slot_type.value_encoding()?),
        );
        if let Some(simple) = contract.simple_mut() {
            simple.domain = self.domain;
            simple.options = self.options.clone();
        }
        let editing_spec = match self.slot_type.kind() {
            TypeKind::Enum => EditingSpec::of_options(self.enum_options()),
            _ => self.editing.clone(),
        };
        let mut slot = InputSlot::new(contract).with_default(self.default_value()?, editing_spec);
        slot.label = self.label.clone();
        slot.description = self.description.clone();
        Ok(slot)
    }

    fn default_value(&self) -> Result<Value> {
        let kind = *self.slot_type.kind();
        if kind == TypeKind::Enum {
            let options = self.enum_options();
            return match &self.default {
                Some(serde_json::Value::String(label)) => EnumValue::from_label(label, &options),
                Some(other) => Err(user_error!(
                    "an Enum's default is one of its options, not {other}"
                )),
                None => options
                    .first()
                    .map(EnumValue::from_option)
                    .ok_or_else(|| user_error!("an Enum has no option").fix("list its options")),
            }
            .map(Value::Enum);
        }
        let Some(payload) = &self.default else {
            return Value::default_of_kind(kind)
                .ok_or_else(|| unsupported_error!("a declared input of kind {kind:?}"));
        };
        // A `Value` is serialized tagged with its kind; the file writes the payload alone.
        let kind_name = serde_json::to_value(kind).internal_context("naming a kind")?;
        let kind_name = kind_name
            .as_str()
            .internal_context("a kind is serialized as its name")?;
        let tagged = serde_json::Value::Object(
            [(kind_name.to_owned(), payload.clone())]
                .into_iter()
                .collect(),
        );
        serde_json::from_value(tagged)
            .with_context(|| format!("reading the default {payload} as a {kind:?}"))
    }

    fn enum_options(&self) -> Vec<EnumOption> {
        (self.options.iter().zip(0..))
            .map(|(option, as_int)| EnumOption {
                as_int,
                as_string: option.as_str().to_owned(),
            })
            .collect()
    }
}

fn is_default_editing(editing: &EditingSpec) -> bool {
    *editing == EditingSpec::default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::{NumberValue, Vector2Value};

    #[test]
    fn a_declaration_array_round_trips() {
        let declared = read(
            r#"[
                {"id": "strength", "label": "Strength", "type": {"kind": "Number"}, "default": 9.81},
                {"id": "mode", "type": {"kind": "Enum"}, "options": ["calm", "wild"], "default": "wild"}
            ]"#,
        );
        let written = serde_json::to_string(&declared).unwrap();
        assert_eq!(read(&written), declared);
    }

    #[test]
    fn a_default_is_read_as_its_kind_holds_it() {
        let declared = read(
            r#"[
                {"id": "strength", "type": {"kind": "Number"}, "default": 9.81},
                {"id": "direction", "type": {"kind": "Vector2"}, "default": [0, -1]},
                {"id": "gain", "type": {"kind": "Number"}}
            ]"#,
        );
        let slots = declared_input_slots(&declared).unwrap();
        assert_eq!(slots[0].default, Some(Value::Number(NumberValue(9.81))));
        assert_eq!(
            slots[1].default,
            Some(Value::Vector2(Vector2Value(glam::DVec2::new(0., -1.))))
        );
        assert_eq!(slots[2].default, Value::default_of_kind(TypeKind::Number));
    }

    #[test]
    fn an_enum_defaults_to_its_named_option_or_its_first() {
        let declared = read(
            r#"[
                {"id": "named", "type": {"kind": "Enum"}, "options": ["calm", "wild"], "default": "wild"},
                {"id": "first", "type": {"kind": "Enum"}, "options": ["calm", "wild"]}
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
            r#"[{"id": "gain", "type": {"kind": "Number"}}, {"id": "gain", "type": {"kind": "Integer"}}]"#,
        );
        assert!(declared_input_slots(&declared).is_err());
    }

    #[test]
    fn a_default_of_another_kind_is_refused() {
        let declared = read(r#"[{"id": "gain", "type": {"kind": "Number"}, "default": "loud"}]"#);
        assert!(declared_input_slots(&declared).is_err());
    }

    #[test]
    fn an_unknown_key_is_refused() {
        let misspelt = r#"[{"id": "gain", "type": {"kind": "Number"}, "defualt": 1}]"#;
        assert!(serde_json::from_str::<Vec<DeclaredInput>>(misspelt).is_err());
    }

    fn read(json: &str) -> Vec<DeclaredInput> {
        serde_json::from_str(json).unwrap()
    }
}
