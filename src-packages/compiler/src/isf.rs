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
    pub IMPORTED: Option<HashMap<String, ImportedImage>>,
    pub PASSES: Option<Vec<Pass>>,
}

#[derive(Deserialize, PartialEq, Debug, Default, Clone)]
#[allow(non_snake_case)] // Field names need to match the ISF spec
pub struct Pass {
    pub TARGET: Option<String>,
    pub PERSISTENT: Option<bool>,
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
        DEFAULT: Option<bool>,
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
    let meta = serde_json::from_str::<Meta>(json)?;
    Ok(meta)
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
}
