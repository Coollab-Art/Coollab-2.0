//! ISF source parsing: split the embedded JSON metadata from the GLSL body and
//! deserialize the metadata into [`Header`], tolerating real-world quirks the spec
//! doesn't document.

use serde::de::Error as _;
use serde::{Deserialize, Deserializer};
use std::collections::HashMap;
use utils::{Error, OptionExt, Result, unsupported_error, user_error};

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum IsfVersion {
    V1,
    V2,
}

/// An ISF's header and code, parsed from its fragment: derived, never stored.
#[derive(Debug)]
pub struct ParsedIsf<'a> {
    pub version: IsfVersion,
    pub header: Header,
    pub code: &'a str,
    /// What loaded, but may not work as the file meant: a version we don't
    /// support, read as ISF 2.0; an image found by an absolute path.
    pub warnings: Vec<Error>,
}

/// Tolerates real-world quirks the official spec doesn't: lowercase keys, version
/// numbers as JSON numbers, literal newlines inside DESCRIPTION strings, booleans
/// as numbers/strings, the v1 `PERSISTENT_BUFFERS` layout.
pub fn parse_isf(isf_text: &str) -> Result<ParsedIsf<'_>> {
    let isf_strings = split_isf(isf_text)?;
    let mut header = parse_header(isf_strings.meta)?;
    let (version, version_warning) = parse_isf_version(&header.ISFVSN);
    resolve_persistent_buffers(&mut header)?;
    let warnings = version_warning
        .into_iter()
        .chain(absolute_import_warnings(&header))
        .collect();
    Ok(ParsedIsf {
        version,
        header,
        code: isf_strings.code,
        warnings,
    })
}

/// An IMPORTED image found by an absolute path loads on the machine it was
/// written on, and nowhere else. Either platform's spelling: the file may
/// come from another one.
fn absolute_import_warnings(header: &Header) -> Vec<Error> {
    let is_absolute = |path: &str| {
        let bytes = path.as_bytes();
        path.starts_with(['/', '\\'])
            || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
    };
    header.IMPORTED
        .iter()
        .flatten()
        .filter(|(_, image)| is_absolute(&image.PATH))
        .map(|(name, image)| {
            user_error!(
                "IMPORTED image '{name}' is found by an absolute path, '{}', which exists on this machine only",
                image.PATH
            )
            .fix("give its path relative to the ISF file, and keep the image next to it")
        })
        .collect()
}

/// A version we don't know is read as ISF 2.0, with a warning saying so.
fn parse_isf_version(isfvsn: &Option<String>) -> (IsfVersion, Option<Error>) {
    match isfvsn.as_deref() {
        None | Some("1") | Some("1.0") | Some("1.0.0") => (IsfVersion::V1, None),
        Some("2") | Some("2.0") | Some("2.0.0") => (IsfVersion::V2, None),
        Some(other) => (
            IsfVersion::V2,
            Some(unsupported_error!(
                "ISF version '{other}': the shader is loaded as ISF 2.0, and may not work as expected"
            )),
        ),
    }
}

/// If the v1 `PERSISTENT_BUFFERS` field is present, move its info into the `PASSES` vec
/// so that the rest of the code always sees v2-style per-pass properties.
fn resolve_persistent_buffers(header: &mut Header) -> Result<()> {
    let persistent_buffers = std::mem::take(&mut header.PERSISTENT_BUFFERS);
    if persistent_buffers.is_empty() {
        return Ok(());
    }

    let passes = header.PASSES.get_or_insert_with(Vec::new);
    for (name, props) in persistent_buffers {
        if let Some(pass) = passes
            .iter_mut()
            .find(|p| p.TARGET.as_deref() == Some(&name))
        {
            // Pass already exists for this target, just update it's properties (NB: shouldn't happen, but just in case)
            pass.PERSISTENT = Some(true);
            pass.FLOAT = props.FLOAT;
            pass.WIDTH = props.WIDTH;
            pass.HEIGHT = props.HEIGHT;
        } else {
            // No pass exists for this target yet, create one
            passes.push(Pass {
                TARGET: Some(name),
                PERSISTENT: Some(true),
                FLOAT: props.FLOAT,
                WIDTH: props.WIDTH,
                HEIGHT: props.HEIGHT,
                DESCRIPTION: None,
            });
        }
    }

    Ok(())
}

struct IsfStrings<'a> {
    meta: &'a str,
    code: &'a str,
}

fn split_isf(s: &str) -> Result<IsfStrings<'_>> {
    let start = s.find("/*").context("ISF comment not found")?;
    let end = s.find("*/").context("ISF comment is not terminated")?;
    Ok(IsfStrings {
        meta: &s[start + 2..end],
        code: &s[end + 2..s.len()],
    })
}

#[derive(Deserialize, PartialEq, Debug, Clone)]
#[expect(
    non_snake_case,
    reason = "field names must match the ISF spec's JSON keys"
)]
pub struct ImportedImage {
    pub PATH: String,
}

#[derive(Deserialize, PartialEq, Debug, Default, Clone)]
#[expect(
    non_snake_case,
    reason = "field names must match the ISF spec's JSON keys"
)]
pub struct Header {
    #[serde(default, deserialize_with = "deserialize_version_number")]
    pub ISFVSN: Option<String>,
    #[serde(default, deserialize_with = "deserialize_version_number")]
    pub VSN: Option<String>,
    pub DESCRIPTION: Option<String>,
    #[serde(default)]
    pub CATEGORIES: Vec<String>, // TODO(ISF) assert we don't support Categories and you should use folder structure instead ?
    #[serde(default)]
    pub INPUTS: Vec<VariableBlueprint>,
    #[serde(default, deserialize_with = "deserialize_imported")]
    pub IMPORTED: Option<HashMap<String, ImportedImage>>,
    pub PASSES: Option<Vec<Pass>>,
    /// ISF v1 syntax for persistent buffers. Resolved into per-pass `PERSISTENT` fields
    /// by `resolve_persistent_buffers()` during parsing, so this is always empty after `parse_isf()`.
    #[serde(default, deserialize_with = "deserialize_persistent_buffers")]
    pub PERSISTENT_BUFFERS: HashMap<String, PersistentBufferProps>,
}

#[derive(Deserialize, PartialEq, Debug, Default, Clone)]
#[expect(
    non_snake_case,
    reason = "field names must match the ISF spec's JSON keys"
)]
pub struct PersistentBufferProps {
    #[serde(default, deserialize_with = "deserialize_bool")]
    pub FLOAT: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_string_or_number")]
    pub WIDTH: Option<String>,
    #[serde(default, deserialize_with = "deserialize_string_or_number")]
    pub HEIGHT: Option<String>,
}

#[derive(Deserialize, PartialEq, Debug, Default, Clone)]
#[expect(
    non_snake_case,
    reason = "field names must match the ISF spec's JSON keys"
)]
pub struct Pass {
    pub TARGET: Option<String>,
    #[serde(default, deserialize_with = "deserialize_bool")]
    pub PERSISTENT: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_bool")]
    pub FLOAT: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_string_or_number")]
    pub WIDTH: Option<String>,
    #[serde(default, deserialize_with = "deserialize_string_or_number")]
    pub HEIGHT: Option<String>,
    pub DESCRIPTION: Option<String>,
}

#[derive(Deserialize, PartialEq, Debug, Clone)]
#[expect(
    non_snake_case,
    reason = "field names must match the ISF spec's JSON keys"
)]
pub struct VariableBlueprint {
    pub NAME: String, // TODO(ISF) in the spec the name shouldn't contain any whitespace, but I think we want to allow this in Coollab (EDIT: there is the LABEL for that, so it's fine having no whitespace here)
    pub LABEL: Option<String>,
    #[serde(flatten)]
    pub input_type: InputType,
}

#[derive(Deserialize, PartialEq, Debug, Clone)]
#[expect(
    non_snake_case,
    reason = "field names must match the ISF spec's JSON keys"
)]
#[serde(tag = "TYPE")]
pub enum InputType {
    #[serde(rename = "bool")]
    Bool {
        #[serde(default, deserialize_with = "deserialize_bool")]
        DEFAULT: Option<bool>,
        #[serde(default, deserialize_with = "deserialize_bool")]
        IDENTITY: Option<bool>,
    },
    #[serde(rename = "float")]
    Float {
        #[serde(default, deserialize_with = "deserialize_option_f64")]
        DEFAULT: Option<f64>,
        #[serde(default, deserialize_with = "deserialize_option_f64")]
        IDENTITY: Option<f64>,
        #[serde(default, deserialize_with = "deserialize_option_f64")]
        MIN: Option<f64>,
        #[serde(default, deserialize_with = "deserialize_option_f64")]
        MAX: Option<f64>,
    },
    #[serde(rename = "long")]
    Long {
        #[serde(default, deserialize_with = "deserialize_option_i64")]
        DEFAULT: Option<i64>, // An option *value* (one of VALUES), not an index into the array - per the ISF spec.
        #[serde(default, deserialize_with = "deserialize_option_i64")]
        IDENTITY: Option<i64>,
        #[serde(default, deserialize_with = "deserialize_vec_i64")]
        VALUES: Vec<i64>,
        #[serde(default)]
        LABELS: Vec<String>,
    },
    #[serde(rename = "point2D")]
    Point2D {
        #[serde(default, deserialize_with = "deserialize_option_f64_array_2")]
        DEFAULT: Option<[f64; 2]>,
        #[serde(default, deserialize_with = "deserialize_option_f64_array_2")]
        IDENTITY: Option<[f64; 2]>,
        #[serde(default, deserialize_with = "deserialize_option_f64_array_2")]
        MIN: Option<[f64; 2]>,
        #[serde(default, deserialize_with = "deserialize_option_f64_array_2")]
        MAX: Option<[f64; 2]>,
    },
    #[serde(rename = "color")]
    Color {
        #[serde(default, deserialize_with = "deserialize_option_color_array")]
        DEFAULT: Option<[f64; 4]>,
        #[serde(default, deserialize_with = "deserialize_option_color_array")]
        IDENTITY: Option<[f64; 4]>,
    },
    #[serde(rename = "image")]
    Image {},
    #[serde(rename = "event")]
    Event {},
    #[serde(rename = "audio")]
    Audio {
        #[serde(default)]
        MAX: Option<usize>,
    },
    #[serde(rename = "audioFFT")]
    AudioFFT {
        #[serde(default)]
        MAX: Option<usize>,
    },
}

/// Deserializes a color array that can be either 3 elements [r, g, b] (alpha defaults to 1.0)
/// or 4 elements [r, g, b, a]. Some real-world ISF shaders omit the alpha component.
/// Each element can be a number or a string representation of a number.
fn deserialize_option_color_array<'de, D>(
    deserializer: D,
) -> std::result::Result<Option<[f64; 4]>, D::Error>
where
    D: Deserializer<'de>,
{
    let Some(raw_values) = Option::<Vec<serde_json::Value>>::deserialize(deserializer)? else {
        return Ok(None);
    };
    let values: Vec<f64> = raw_values
        .iter()
        .map(value_to_f64)
        .collect::<std::result::Result<_, _>>()
        .map_err(D::Error::custom)?;
    match values.len() {
        3 => Ok(Some([values[0], values[1], values[2], 1.0])),
        4 => Ok(Some([values[0], values[1], values[2], values[3]])),
        n => Err(D::Error::custom(format!(
            "expected 3 or 4 elements for color array, got {n}"
        ))),
    }
}

fn value_to_f64(value: &serde_json::Value) -> Result<f64> {
    match value {
        serde_json::Value::Number(n) => n.as_f64().with_context(|| format!("invalid number: {n}")),
        serde_json::Value::String(s) => s
            .parse::<f64>()
            .map_err(|_| user_error!("expected a number, got \"{s}\"")),
        other => Err(user_error!("expected a number, got {other}")),
    }
}

/// A JSON number written with a decimal point (`3.0`) still counts as an
/// integer here - ISF files in the wild do that.
fn value_to_i64(value: &serde_json::Value) -> Result<i64> {
    match value {
        serde_json::Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|v| v as i64))
            .with_context(|| format!("invalid number: {n}")),
        serde_json::Value::String(s) => s
            .parse::<f64>()
            .map(|v| v as i64)
            .map_err(|_| user_error!("expected a number, got \"{s}\"")),
        other => Err(user_error!("expected a number, got {other}")),
    }
}

/// ISF allows numeric values to be specified as strings (e.g. `"0.7"` instead of `0.7`).
fn deserialize_option_f64<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<f64>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    match value {
        Some(v) => value_to_f64(&v).map(Some).map_err(D::Error::custom),
        None => Ok(None),
    }
}

/// ISF allows numeric values to be specified as strings (e.g. `"2"` instead of `2`).
/// A fractional value (`2.5` or `"2.5"`) is truncated toward zero.
fn deserialize_option_i64<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<i64>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    match value {
        Some(v) => value_to_i64(&v).map(Some).map_err(D::Error::custom),
        None => Ok(None),
    }
}

/// ISF allows numeric array values to be specified as strings.
fn deserialize_vec_i64<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Vec<i64>, D::Error> {
    let values = Vec::<serde_json::Value>::deserialize(deserializer)?;
    values
        .iter()
        .map(value_to_i64)
        .collect::<std::result::Result<_, _>>()
        .map_err(D::Error::custom)
}

/// ISF allows numeric array values to be specified as strings.
fn deserialize_option_f64_array_2<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<[f64; 2]>, D::Error> {
    let Some(raw_values) = Option::<Vec<serde_json::Value>>::deserialize(deserializer)? else {
        return Ok(None);
    };
    if raw_values.len() != 2 {
        return Err(D::Error::custom(format!(
            "expected 2 elements for point2D array, got {}",
            raw_values.len()
        )));
    }
    let values: Vec<f64> = raw_values
        .iter()
        .map(value_to_f64)
        .collect::<std::result::Result<_, _>>()
        .map_err(D::Error::custom)?;
    Ok(Some([values[0], values[1]]))
}

fn parse_header(json: &str) -> Result<Header> {
    let sanitized = sanitize_json_control_characters(json);
    let value: serde_json::Value = serde_json::from_str(&sanitized)?;
    let normalized = uppercase_json_keys(value);
    let meta: Header = serde_json::from_value(normalized)?;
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
                    let new_val = if upper_key == "IMPORTED" || upper_key == "PERSISTENT_BUFFERS" {
                        // Preserve the keys inside `IMPORTED` and `PERSISTENT_BUFFERS` entries,
                        // since those are names referenced in shader code and must stay as-is
                        match val {
                            serde_json::Value::Object(inner_map) => serde_json::Value::Object(
                                inner_map
                                    .into_iter()
                                    .map(|(name, inner_val)| (name, uppercase_json_keys(inner_val)))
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

/// ISF allows boolean values to be specified as actual bools, numbers (strictly positive = true,
/// otherwise false), or strings ("true"/"false", case-insensitive).
fn deserialize_bool<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<bool>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    match value {
        Some(serde_json::Value::Number(n)) => Ok(Some(n.as_f64().is_some_and(|v| v != 0.0))),
        Some(serde_json::Value::String(s)) => match s.to_lowercase().as_str() {
            "true" => Ok(Some(true)),
            "false" => Ok(Some(false)),
            _ => Err(serde::de::Error::custom(format!(
                "expected \"true\" or \"false\", got \"{s}\""
            ))),
        },
        other => {
            serde_json::from_value(serde_json::Value::from(other)).map_err(serde::de::Error::custom)
        }
    }
}

/// ISF v1 `PERSISTENT_BUFFERS` can be either:
/// - An array of buffer names: `["bufA", "bufB"]`
/// - A dict with per-buffer properties: `{"bufA": {"FLOAT": true, "WIDTH": "$WIDTH"}}`
///
/// The dict form is handled by serde's default HashMap deserialization;
/// only the array form needs custom handling.
fn deserialize_persistent_buffers<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<HashMap<String, PersistentBufferProps>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    match value {
        serde_json::Value::Array(arr) => {
            let mut map = HashMap::new();
            for item in arr {
                if let serde_json::Value::String(name) = item {
                    map.insert(
                        name,
                        PersistentBufferProps {
                            FLOAT: None,
                            WIDTH: None,
                            HEIGHT: None,
                        },
                    );
                } else {
                    return Err(serde::de::Error::custom(
                        "PERSISTENT_BUFFERS array must only contain strings",
                    ));
                }
            }
            Ok(map)
        }
        other => serde_json::from_value(other).map_err(serde::de::Error::custom),
    }
}

/// Some ISF shaders use an empty array `[]` instead of `{}` for IMPORTED.
/// Treat empty arrays as None since they can't contain valid imported image entries.
fn deserialize_imported<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<HashMap<String, ImportedImage>>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    match value {
        Some(serde_json::Value::Array(arr)) if arr.is_empty() => Ok(None),
        other => {
            serde_json::from_value(serde_json::Value::from(other)).map_err(serde::de::Error::custom)
        }
    }
}

/// ISF allows WIDTH/HEIGHT to be specified as strings (e.g. "$WIDTH/2") or as
/// numbers (e.g. 1, 2.5). Convert numbers to strings so the expression evaluator
/// can handle them uniformly.
fn deserialize_string_or_number<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<String>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    match value {
        Some(serde_json::Value::Number(number)) => Ok(Some(format!("{number}"))),
        other => {
            serde_json::from_value(serde_json::Value::from(other)).map_err(serde::de::Error::custom)
        }
    }
}

/// Some ISF shaders incorrectly use a Number instead of a String for version numbers
/// and since the official implementation supports it, we should too
fn deserialize_version_number<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<String>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    match value {
        Some(serde_json::Value::Number(number)) => Ok(Some(format!("{number}"))),
        other => {
            serde_json::from_value(serde_json::Value::from(other)).map_err(serde::de::Error::custom)
        }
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
            parse_header(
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
            Header {
                DESCRIPTION: Some("Test".to_owned()),
                CATEGORIES: vec![],
                INPUTS: vec![VariableBlueprint {
                    NAME: "speed".to_owned(),
                    LABEL: None,
                    input_type: InputType::Float {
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
            parse_header(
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
            Header {
                DESCRIPTION: Some("Test".to_owned()),
                CATEGORIES: vec![],
                INPUTS: vec![VariableBlueprint {
                    NAME: "speed".to_owned(),
                    LABEL: None,
                    input_type: InputType::Float {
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

    /// An absolute path works only on the machine the shader was written on.
    #[test]
    fn an_imported_image_with_an_absolute_path_warns() {
        // `path` as JSON spells it: a backslash is doubled.
        let isf_with = |path: &str| {
            format!(
                r#"/*{{"ISFVSN": "2", "IMPORTED": {{"noise": {{"PATH": "{path}"}}}}}}*/
void main() {{}}"#
            )
        };
        for absolute in [
            "C:/textures/noise.png",
            "/home/me/noise.png",
            r"C:\\noise.png",
        ] {
            let text = isf_with(absolute);
            assert_eq!(parse_isf(&text).unwrap().warnings.len(), 1, "{absolute}");
        }
        let text = isf_with("textures/noise.png");
        assert!(parse_isf(&text).unwrap().warnings.is_empty());
    }

    #[test]
    fn test_imported_image_names_are_preserved() {
        let meta = parse_header(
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
            parse_header(
                r#"
{
  "DESCRIPTION": "Test",
  "CATEGORIES": [],
  "INPUTS": []
}
    "#
            )
            .unwrap(),
            Header {
                DESCRIPTION: Some("Test".to_owned()),
                CATEGORIES: vec![],
                INPUTS: vec![],
                ..Default::default()
            }
        );
        // INPUTS
        assert_eq!(
            parse_header(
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
            Header {
                CATEGORIES: vec![],
                INPUTS: vec![VariableBlueprint {
                    NAME: "flashToggle".to_owned(),
                    LABEL: None,
                    input_type: InputType::Bool {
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
        assert_eq!(pass.PERSISTENT, Some(true));

        let pass: Pass = serde_json::from_str(r#"{"FLOAT": -0.5}"#).unwrap();
        assert_eq!(pass.FLOAT, Some(true));
    }

    #[test]
    fn test_pass_bool_absent_is_none() {
        let pass: Pass = serde_json::from_str(r#"{}"#).unwrap();
        assert_eq!(pass.PERSISTENT, None);
        assert_eq!(pass.FLOAT, None);
    }

    #[test]
    fn test_parse_header_with_literal_newlines_in_string() {
        // Some ISF shaders have literal newlines in DESCRIPTION - invalid JSON but common in the wild
        parse_header(
            "{ \"DESCRIPTION\": \"line1\nline2\nline3\", \"CATEGORIES\": [], \"INPUTS\": [] }",
        )
        .unwrap();
    }

    #[test]
    fn test_bool_input_default_from_number() {
        let meta = parse_header(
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
            meta.INPUTS[0].input_type,
            InputType::Bool {
                DEFAULT: Some(true),
                IDENTITY: None,
            }
        );
    }

    #[test]
    fn test_pass_bool_from_strings() {
        let pass: Pass =
            serde_json::from_str(r#"{"PERSISTENT": "true", "FLOAT": "FALSE"}"#).unwrap();
        assert_eq!(pass.PERSISTENT, Some(true));
        assert_eq!(pass.FLOAT, Some(false));

        let pass: Pass = serde_json::from_str(r#"{"PERSISTENT": "True"}"#).unwrap();
        assert_eq!(pass.PERSISTENT, Some(true));
    }

    #[test]
    fn test_bool_input_default_from_string() {
        let meta = parse_header(
            r#"
{
  "CATEGORIES": [],
  "INPUTS": [
    {
      "NAME": "toggle",
      "TYPE": "bool",
      "DEFAULT": "FALSE"
    }
  ]
}
            "#,
        )
        .unwrap();
        assert_eq!(
            meta.INPUTS[0].input_type,
            InputType::Bool {
                DEFAULT: Some(false),
                IDENTITY: None,
            }
        );
    }

    #[test]
    fn test_version_missing_is_v1() {
        assert_eq!(parse_isf_version(&None).0, IsfVersion::V1);
    }

    #[test]
    fn test_version_1_variants() {
        assert_eq!(parse_isf_version(&Some("1".to_owned())).0, IsfVersion::V1);
        assert_eq!(parse_isf_version(&Some("1.0".to_owned())).0, IsfVersion::V1);
        assert_eq!(
            parse_isf_version(&Some("1.0.0".to_owned())).0,
            IsfVersion::V1
        );
    }

    #[test]
    fn test_version_2_variants() {
        assert_eq!(parse_isf_version(&Some("2".to_owned())).0, IsfVersion::V2);
        assert_eq!(parse_isf_version(&Some("2.0".to_owned())).0, IsfVersion::V2);
        assert_eq!(
            parse_isf_version(&Some("2.0.0".to_owned())).0,
            IsfVersion::V2
        );
    }

    #[test]
    fn test_version_unknown_warns_but_returns_v2() {
        let (version, warning) = parse_isf_version(&Some("3".to_owned()));
        assert_eq!(version, IsfVersion::V2);
        assert_eq!(
            warning.map(|warning| warning.kind()),
            Some(utils::ErrorKind::Unsupported)
        );
        assert!(parse_isf_version(&Some("2.0".to_owned())).1.is_none());
        assert_eq!(parse_isf_version(&Some("3".to_owned())).0, IsfVersion::V2);
        assert_eq!(parse_isf_version(&Some("3.0".to_owned())).0, IsfVersion::V2);
        assert_eq!(parse_isf_version(&Some("abc".to_owned())).0, IsfVersion::V2);
    }

    #[test]
    fn test_parsing_version_from_number_instead_of_string() {
        assert_eq!(
            parse_isf_version(&parse_header(r#"{"ISFVSN": 1.0}"#).unwrap().ISFVSN).0,
            IsfVersion::V1
        );
        assert_eq!(
            parse_isf_version(&parse_header(r#"{"ISFVSN": 1}"#).unwrap().ISFVSN).0,
            IsfVersion::V1
        );
        assert_eq!(
            parse_isf_version(&parse_header(r#"{"ISFVSN": 2.0}"#).unwrap().ISFVSN).0,
            IsfVersion::V2
        );
        assert_eq!(
            parse_isf_version(&parse_header(r#"{"ISFVSN": 2}"#).unwrap().ISFVSN).0,
            IsfVersion::V2
        );
    }

    #[test]
    fn test_persistent_buffers_array_form() {
        let isf = parse_isf(
            r#"/*{
  "PASSES": [
    {"TARGET": "bufA"},
    {"TARGET": "bufB"}
  ],
  "PERSISTENT_BUFFERS": ["bufA"]
}*/
void main() {}"#,
        )
        .unwrap();
        assert_eq!(isf.version, IsfVersion::V1);
        let passes = isf.header.PASSES.unwrap();
        assert_eq!(passes[0].PERSISTENT, Some(true));
        assert_eq!(passes[1].PERSISTENT, None);
    }

    #[test]
    fn test_persistent_buffers_dict_form() {
        let isf = parse_isf(
            r#"/*{
  "PASSES": [
    {"TARGET": "bufA"}
  ],
  "PERSISTENT_BUFFERS": {
    "bufA": {"FLOAT": true, "WIDTH": "$WIDTH/2", "HEIGHT": "$HEIGHT/2"}
  }
}*/
void main() {}"#,
        )
        .unwrap();
        let passes = isf.header.PASSES.unwrap();
        assert_eq!(passes[0].PERSISTENT, Some(true));
        assert_eq!(passes[0].FLOAT, Some(true));
        assert_eq!(passes[0].WIDTH.as_deref(), Some("$WIDTH/2"));
        assert_eq!(passes[0].HEIGHT.as_deref(), Some("$HEIGHT/2"));
    }

    #[test]
    fn test_persistent_buffers_creates_pass_if_missing() {
        let isf = parse_isf(
            r#"/*{
  "PERSISTENT_BUFFERS": ["myBuffer"]
}*/
void main() {}"#,
        )
        .unwrap();
        let passes = isf.header.PASSES.unwrap();
        assert_eq!(passes.len(), 1);
        assert_eq!(passes[0].TARGET.as_deref(), Some("myBuffer"));
        assert_eq!(passes[0].PERSISTENT, Some(true));
    }

    #[test]
    fn test_persistent_buffers_consumed_after_parsing() {
        let isf = parse_isf(
            r#"/*{
  "PERSISTENT_BUFFERS": ["bufA"]
}*/
void main() {}"#,
        )
        .unwrap();
        assert!(isf.header.PERSISTENT_BUFFERS.is_empty());
    }

    #[test]
    fn test_persistent_buffers_lowercase_keys() {
        let isf = parse_isf(
            r#"/*{
  "passes": [
    {"target": "bufA"}
  ],
  "persistent_buffers": {
    "bufA": {"float": true}
  }
}*/
void main() {}"#,
        )
        .unwrap();
        let passes = isf.header.PASSES.unwrap();
        assert_eq!(passes[0].PERSISTENT, Some(true));
        assert_eq!(passes[0].FLOAT, Some(true));
    }

    #[test]
    fn test_pass_width_height_from_integers() {
        let pass: Pass =
            serde_json::from_str(r#"{"TARGET": "buf", "WIDTH": 1, "HEIGHT": 1}"#).unwrap();
        assert_eq!(pass.WIDTH.as_deref(), Some("1"));
        assert_eq!(pass.HEIGHT.as_deref(), Some("1"));
    }

    #[test]
    fn test_pass_width_height_from_floats() {
        let pass: Pass =
            serde_json::from_str(r#"{"TARGET": "buf", "WIDTH": 1.5, "HEIGHT": 2.0}"#).unwrap();
        assert_eq!(pass.WIDTH.as_deref(), Some("1.5"));
        assert_eq!(pass.HEIGHT.as_deref(), Some("2.0"));
    }

    #[test]
    fn test_pass_width_height_from_strings() {
        let pass: Pass =
            serde_json::from_str(r#"{"WIDTH": "$WIDTH/2", "HEIGHT": "$HEIGHT/2"}"#).unwrap();
        assert_eq!(pass.WIDTH.as_deref(), Some("$WIDTH/2"));
        assert_eq!(pass.HEIGHT.as_deref(), Some("$HEIGHT/2"));
    }

    #[test]
    fn test_pass_width_height_absent_is_none() {
        let pass: Pass = serde_json::from_str(r#"{}"#).unwrap();
        assert_eq!(pass.WIDTH, None);
        assert_eq!(pass.HEIGHT, None);
    }

    #[test]
    fn test_float_default_from_string() {
        let isf = parse_isf(
            r#"/*{ "INPUTS": [{ "TYPE": "float", "NAME": "x", "DEFAULT": "0.7" }] }*/
void main() {}"#,
        )
        .unwrap();
        assert_eq!(
            isf.header.INPUTS[0].input_type,
            InputType::Float {
                DEFAULT: Some(0.7),
                IDENTITY: None,
                MIN: None,
                MAX: None,
            }
        );
    }

    #[test]
    fn test_float_min_max_from_strings() {
        let isf = parse_isf(
            r#"/*{ "INPUTS": [{ "TYPE": "float", "NAME": "x", "MIN": "0.0", "MAX": "1.0" }] }*/
void main() {}"#,
        )
        .unwrap();
        assert_eq!(
            isf.header.INPUTS[0].input_type,
            InputType::Float {
                DEFAULT: None,
                IDENTITY: None,
                MIN: Some(0.0),
                MAX: Some(1.0),
            }
        );
    }

    #[test]
    fn test_long_default_from_string() {
        let isf = parse_isf(
            r#"/*{ "INPUTS": [{ "TYPE": "long", "NAME": "x", "DEFAULT": "2", "VALUES": [0, 1, 2], "LABELS": ["a", "b", "c"] }] }*/
void main() {}"#,
        )
        .unwrap();
        assert_eq!(
            isf.header.INPUTS[0].input_type,
            InputType::Long {
                DEFAULT: Some(2),
                IDENTITY: None,
                VALUES: vec![0, 1, 2],
                LABELS: vec!["a".to_owned(), "b".to_owned(), "c".to_owned()],
            }
        );
    }

    #[test]
    fn test_long_values_from_strings() {
        let isf = parse_isf(
            r#"/*{ "INPUTS": [{ "TYPE": "long", "NAME": "x", "VALUES": ["0", "1", "2"], "LABELS": ["a", "b", "c"] }] }*/
void main() {}"#,
        )
        .unwrap();
        assert_eq!(
            isf.header.INPUTS[0].input_type,
            InputType::Long {
                DEFAULT: None,
                IDENTITY: None,
                VALUES: vec![0, 1, 2],
                LABELS: vec!["a".to_owned(), "b".to_owned(), "c".to_owned()],
            }
        );
    }

    #[test]
    fn test_long_values_mixed_strings_and_numbers() {
        let isf = parse_isf(
            r#"/*{ "INPUTS": [{ "TYPE": "long", "NAME": "x", "VALUES": [0, "1", 2], "LABELS": ["a", "b", "c"] }] }*/
void main() {}"#,
        )
        .unwrap();
        assert_eq!(
            isf.header.INPUTS[0].input_type,
            InputType::Long {
                DEFAULT: None,
                IDENTITY: None,
                VALUES: vec![0, 1, 2],
                LABELS: vec!["a".to_owned(), "b".to_owned(), "c".to_owned()],
            }
        );
    }

    #[test]
    fn test_point2d_default_from_strings() {
        let isf = parse_isf(
            r#"/*{ "INPUTS": [{ "TYPE": "point2D", "NAME": "p", "DEFAULT": ["0.5", "0.5"] }] }*/
void main() {}"#,
        )
        .unwrap();
        assert_eq!(
            isf.header.INPUTS[0].input_type,
            InputType::Point2D {
                DEFAULT: Some([0.5, 0.5]),
                IDENTITY: None,
                MIN: None,
                MAX: None,
            }
        );
    }

    #[test]
    fn test_color_default_from_strings() {
        let isf = parse_isf(
            r#"/*{ "INPUTS": [{ "TYPE": "color", "NAME": "c", "DEFAULT": ["1.0", "0.0", "0.0", "1.0"] }] }*/
void main() {}"#,
        )
        .unwrap();
        assert_eq!(
            isf.header.INPUTS[0].input_type,
            InputType::Color {
                DEFAULT: Some([1.0, 0.0, 0.0, 1.0]),
                IDENTITY: None,
            }
        );
    }

    #[test]
    fn test_color_3_elements_from_strings() {
        let isf = parse_isf(
            r#"/*{ "INPUTS": [{ "TYPE": "color", "NAME": "c", "DEFAULT": ["1.0", "0.0", "0.0"] }] }*/
void main() {}"#,
        )
        .unwrap();
        assert_eq!(
            isf.header.INPUTS[0].input_type,
            InputType::Color {
                DEFAULT: Some([1.0, 0.0, 0.0, 1.0]),
                IDENTITY: None,
            }
        );
    }

    #[test]
    fn test_color_mixed_strings_and_numbers() {
        let isf = parse_isf(
            r#"/*{ "INPUTS": [{ "TYPE": "color", "NAME": "c", "DEFAULT": [1.0, "0.0", 0.0, "1.0"] }] }*/
void main() {}"#,
        )
        .unwrap();
        assert_eq!(
            isf.header.INPUTS[0].input_type,
            InputType::Color {
                DEFAULT: Some([1.0, 0.0, 0.0, 1.0]),
                IDENTITY: None,
            }
        );
    }
}
