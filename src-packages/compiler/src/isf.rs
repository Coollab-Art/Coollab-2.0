use crate::error::Result;
use serde::Deserialize;
use std::collections::HashMap;

// TODO rename the file as parse_isf, and put it in the same folder as compile_isf

#[derive(Debug)]
pub struct Isf<'a> {
    pub meta: Meta,
    pub code: &'a str,
}

pub fn parse_isf(isf_text: &str) -> Result<Isf<'_>> {
    let isf_strings = split_isf(isf_text)?;
    let meta = parse_meta(isf_strings.meta)?;
    Ok(Isf {
        meta,
        code: isf_strings.code,
    })
}

struct IsfStrings<'a> {
    meta: &'a str,
    code: &'a str,
}

fn split_isf(s: &str) -> Result<IsfStrings<'_>> {
    let start = s.find("/*").ok_or("ISF comment not found")?;
    let end = s.find("*/").ok_or("ISF comment is not terminated")?;
    Ok(IsfStrings {
        meta: &s[start + 2..end],
        code: &s[end + 2..s.len()],
    })
}

#[derive(Deserialize, PartialEq, Debug)]
#[allow(non_snake_case)] // Field names need to match the ISF spec
pub struct ImportedImage {
    pub PATH: String,
}

#[derive(Deserialize, PartialEq, Debug, Default)]
#[allow(non_snake_case)] // Field names need to match the ISF spec
pub struct Meta {
    pub ISFVSN: Option<String>, // TODO assert that we only support version 2.0
    pub VSN: Option<String>,
    pub DESCRIPTION: Option<String>,
    pub CATEGORIES: Vec<String>, // TODO assert we don't support Categories and you should use folder structure instead ? // TODO make this an Option?
    pub INPUTS: Vec<VariableBlueprint>, // TODO make this an Option?
    #[serde(default, deserialize_with = "deserialize_imported")]
    pub IMPORTED: Option<HashMap<String, ImportedImage>>,
    pub PASSES: Option<Vec<Pass>>,
}

#[derive(Deserialize, PartialEq, Debug, Default, Clone)]
#[allow(non_snake_case)] // Field names need to match the ISF spec
pub struct Pass {
    pub TARGET: Option<String>,
    #[serde(default, deserialize_with = "deserialize_from_bool_or_number")]
    pub PERSISTENT: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_from_bool_or_number")]
    pub FLOAT: Option<bool>,
    pub WIDTH: Option<String>,
    pub HEIGHT: Option<String>,
    pub DESCRIPTION: Option<String>,
}

#[derive(Deserialize, PartialEq, Debug)]
#[allow(non_snake_case)] // Field names need to match the ISF spec
pub struct VariableBlueprint {
    pub NAME: String, // TODO in the spec the name shouldn't contain any whitespace, but I think we want to allow this in Coollab (EDIT: there is the LABEL for that, so it's fine having no whitespace here)
    pub LABEL: Option<String>,
    #[serde(flatten)]
    pub metadata: Metadata,
}

#[derive(Deserialize, PartialEq, Debug)]
#[allow(non_snake_case)] // Field names need to match the ISF spec
#[serde(tag = "TYPE")]
pub enum Metadata {
    #[serde(rename = "bool")]
    Bool {
        #[serde(default, deserialize_with = "deserialize_from_bool_or_number")]
        DEFAULT: Option<bool>,
        #[serde(default, deserialize_with = "deserialize_from_bool_or_number")]
        IDENTITY: Option<bool>,
    },
    #[serde(rename = "float")]
    Float {
        DEFAULT: Option<f32>,
        IDENTITY: Option<f32>,
        MIN: Option<f32>,
        MAX: Option<f32>,
    },
    #[serde(rename = "long")]
    Long {
        DEFAULT: Option<usize>, // We use usize because this is an index into the VALUES/LABELS array, not an i32 like the content of the VALUES (at least I have to assume so, since the spec is unclear about this)
        IDENTITY: Option<usize>,
        VALUES: Vec<i32>,
        LABELS: Vec<String>,
    },
    #[serde(rename = "point2D")]
    Point2D {
        DEFAULT: Option<[f32; 2]>,
        IDENTITY: Option<[f32; 2]>,
        MIN: Option<[f32; 2]>,
        MAX: Option<[f32; 2]>,
    },
    #[serde(rename = "color")]
    Color {
        DEFAULT: Option<[f32; 4]>,
        IDENTITY: Option<[f32; 4]>,
    },
    #[serde(rename = "image")]
    Image {},
    #[serde(rename = "event")]
    Event {},
}

fn parse_meta(json: &str) -> Result<Meta> {
    let sanitized = sanitize_json_control_characters(json);
    let value: serde_json::Value = serde_json::from_str(&sanitized)?;
    let normalized = uppercase_json_keys(value);
    let meta: Meta = serde_json::from_value(normalized)?;
    Ok(meta)
}

/// Replace control characters (newlines, tabs, etc.) inside JSON string values
/// with spaces. Some real-world ISF shaders have literal newlines in their
/// DESCRIPTION field, which is invalid JSON.
fn sanitize_json_control_characters(json: &str) -> String {
    let mut result = String::with_capacity(json.len());
    let mut in_string = false;
    let mut chars = json.chars();
    while let Some(ch) = chars.next() {
        if in_string {
            if ch == '\\' {
                result.push(ch);
                if let Some(next) = chars.next() {
                    result.push(next);
                }
            } else if ch == '"' {
                in_string = false;
                result.push(ch);
            } else if ch.is_control() {
                result.push(' ');
            } else {
                result.push(ch);
            }
        } else {
            if ch == '"' {
                in_string = true;
            }
            result.push(ch);
        }
    }
    result
}

/// Recursively uppercases all JSON object keys so that ISF metadata parsing
/// is case-insensitive (some real-world ISF shaders use lowercase keys).
fn uppercase_json_keys(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => {
            let new_map = map
                .into_iter()
                .map(|(key, val)| {
                    let upper_key = key.to_uppercase();
                    let new_val = if upper_key == "IMPORTED" {
                        // Preserve the keys inside `IMPORTED` entries, since those are image names referenced in shader code and must stay as-is
                        match val {
                            serde_json::Value::Object(imported_map) => serde_json::Value::Object(
                                imported_map
                                    .into_iter()
                                    .map(|(image_name, image_val)| {
                                        (image_name, uppercase_json_keys(image_val))
                                    })
                                    .collect(),
                            ),
                            other => other,
                        }
                    } else {
                        uppercase_json_keys(val)
                    };
                    (upper_key, new_val)
                })
                .collect();
            serde_json::Value::Object(new_map)
        }
        serde_json::Value::Array(arr) => {
            serde_json::Value::Array(arr.into_iter().map(uppercase_json_keys).collect())
        }
        other => other,
    }
}

/// ISF allows boolean values to be specified as numbers (strictly positive = true, otherwise false).
fn deserialize_from_bool_or_number<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<bool>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    match value {
        None => Ok(None),
        Some(serde_json::Value::Bool(b)) => Ok(Some(b)),
        Some(serde_json::Value::Number(n)) => Ok(Some(n.as_f64().is_some_and(|v| v > 0.0))),
        Some(other) => Err(serde::de::Error::custom(format!(
            "expected bool or number, got {other}"
        ))),
    }
}

/// Some ISF shaders use an empty array `[]` instead of `{}` for IMPORTED.
/// Treat empty arrays as None since they can't contain valid imported image entries.
fn deserialize_imported<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<HashMap<String, ImportedImage>>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    match value {
        None => Ok(None),
        Some(serde_json::Value::Object(map)) => {
            let map: HashMap<String, ImportedImage> =
                serde_json::from_value(serde_json::Value::Object(map))
                    .map_err(serde::de::Error::custom)?;
            if map.is_empty() {
                Ok(None)
            } else {
                Ok(Some(map))
            }
        }
        Some(serde_json::Value::Array(arr)) if arr.is_empty() => Ok(None),
        Some(serde_json::Value::Array(_)) => Err(serde::de::Error::custom(
            "IMPORTED should be an object, not a non-empty array",
        )),
        Some(other) => Err(serde::de::Error::custom(format!(
            "expected object or empty array for IMPORTED, got {other}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_splitting_meta_and_code() {
        let isf_text = r#"/*
{
  "DESCRIPTION": "Test",
  "CATEGORIES": [],
  "INPUTS": []
}
*/int bob;

void main()
{
    return stuff;
}
"#;

        let isf_split = split_isf(isf_text).unwrap();
        assert_eq!(
            without_whitespace(isf_split.meta),
            r#"{"DESCRIPTION":"Test","CATEGORIES":[],"INPUTS":[]}"#
        );
        assert_eq!(
            without_whitespace(isf_split.code),
            r#"intbob;voidmain(){returnstuff;}"#
        );
    }

    fn without_whitespace(text: &str) -> String {
        text.chars().filter(|c| !c.is_whitespace()).collect()
    }

    #[test]
    fn test_parsing_meta_with_lowercase_keys() {
        assert_eq!(
            parse_meta(
                r#"
{
  "description": "Test",
  "categories": [],
  "inputs": [
    {
      "name": "speed",
      "type": "float",
      "default": 1.0,
      "min": 0.0,
      "max": 10.0
    }
  ]
}
    "#
            )
            .unwrap(),
            Meta {
                DESCRIPTION: Some("Test".to_owned()),
                CATEGORIES: vec![],
                INPUTS: vec![VariableBlueprint {
                    NAME: "speed".to_owned(),
                    LABEL: None,
                    metadata: Metadata::Float {
                        DEFAULT: Some(1.0),
                        IDENTITY: None,
                        MIN: Some(0.0),
                        MAX: Some(10.0),
                    },
                }],
                ..Default::default()
            }
        );
    }

    #[test]
    fn test_parsing_meta_with_mixed_case_keys() {
        assert_eq!(
            parse_meta(
                r#"
{
  "Description": "Test",
  "Categories": [],
  "Inputs": [
    {
      "Name": "speed",
      "Type": "float",
      "Default": 1.0,
      "Min": 0.0,
      "Max": 10.0
    }
  ]
}
    "#
            )
            .unwrap(),
            Meta {
                DESCRIPTION: Some("Test".to_owned()),
                CATEGORIES: vec![],
                INPUTS: vec![VariableBlueprint {
                    NAME: "speed".to_owned(),
                    LABEL: None,
                    metadata: Metadata::Float {
                        DEFAULT: Some(1.0),
                        IDENTITY: None,
                        MIN: Some(0.0),
                        MAX: Some(10.0),
                    },
                }],
                ..Default::default()
            }
        );
    }

    #[test]
    fn test_imported_image_names_are_preserved() {
        let meta = parse_meta(
            r#"
{
  "imported": {
    "myNoise": { "path": "noise.png" }
  },
  "categories": [],
  "inputs": []
}
    "#,
        )
        .unwrap();
        let imported = meta.IMPORTED.unwrap();
        assert!(imported.contains_key("myNoise"));
        assert_eq!(imported["myNoise"].PATH, "noise.png");
    }

    #[test]
    fn test_parsing_meta() {
        // Simple
        assert_eq!(
            parse_meta(
                r#"
{
  "DESCRIPTION": "Test",
  "CATEGORIES": [],
  "INPUTS": []
}
    "#
            )
            .unwrap(),
            Meta {
                DESCRIPTION: Some("Test".to_owned()),
                CATEGORIES: vec![],
                INPUTS: vec![],
                ..Default::default()
            }
        );
        // INPUTS
        assert_eq!(
            parse_meta(
                r#"
{
  "CATEGORIES": [],
  "INPUTS": [
    {
	  "NAME": "flashToggle",
	  "TYPE": "bool",
	  "DEFAULT": true
    }
  ]
}
    "#
            )
            .unwrap(),
            Meta {
                CATEGORIES: vec![],
                INPUTS: vec![VariableBlueprint {
                    NAME: "flashToggle".to_owned(),
                    LABEL: None,
                    metadata: Metadata::Bool {
                        DEFAULT: Some(true),
                        IDENTITY: None,
                    },
                }],
                ..Default::default()
            }
        );
    }

    #[test]
    fn test_pass_bool_from_numbers() {
        let pass: Pass = serde_json::from_str(r#"{"PERSISTENT": 1, "FLOAT": 0}"#).unwrap();
        assert_eq!(pass.PERSISTENT, Some(true));
        assert_eq!(pass.FLOAT, Some(false));
    }

    #[test]
    fn test_pass_bool_from_actual_bools() {
        let pass: Pass = serde_json::from_str(r#"{"PERSISTENT": true, "FLOAT": false}"#).unwrap();
        assert_eq!(pass.PERSISTENT, Some(true));
        assert_eq!(pass.FLOAT, Some(false));
    }

    #[test]
    fn test_pass_bool_from_floats() {
        let pass: Pass = serde_json::from_str(r#"{"PERSISTENT": 1.5}"#).unwrap();
        assert_eq!(pass.PERSISTENT, Some(true));

        let pass: Pass = serde_json::from_str(r#"{"PERSISTENT": 0.0}"#).unwrap();
        assert_eq!(pass.PERSISTENT, Some(false));
    }

    #[test]
    fn test_pass_bool_from_negative_numbers() {
        let pass: Pass = serde_json::from_str(r#"{"PERSISTENT": -1}"#).unwrap();
        assert_eq!(pass.PERSISTENT, Some(false));

        let pass: Pass = serde_json::from_str(r#"{"FLOAT": -0.5}"#).unwrap();
        assert_eq!(pass.FLOAT, Some(false));
    }

    #[test]
    fn test_pass_bool_absent_is_none() {
        let pass: Pass = serde_json::from_str(r#"{}"#).unwrap();
        assert_eq!(pass.PERSISTENT, None);
        assert_eq!(pass.FLOAT, None);
    }

    #[test]
    fn test_parse_meta_with_literal_newlines_in_string() {
        // Some ISF shaders have literal newlines in DESCRIPTION — invalid JSON but common in the wild
        parse_meta(
            "{ \"DESCRIPTION\": \"line1\nline2\nline3\", \"CATEGORIES\": [], \"INPUTS\": [] }",
        )
        .unwrap();
    }

    #[test]
    fn test_bool_input_default_from_number() {
        let meta = parse_meta(
            r#"
{
  "CATEGORIES": [],
  "INPUTS": [
    {
      "NAME": "toggle",
      "TYPE": "bool",
      "DEFAULT": 1
    }
  ]
}
            "#,
        )
        .unwrap();
        assert_eq!(
            meta.INPUTS[0].metadata,
            Metadata::Bool {
                DEFAULT: Some(true),
                IDENTITY: None,
            }
        );
    }
}
