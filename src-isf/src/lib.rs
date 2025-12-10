use serde::Deserialize;

// ISF Spec: https://github.com/mrRay/ISF_Spec/

struct IsfStrings<'a> {
    meta: &'a str,
    code: &'a str,
}

fn split_isf(s: &str) -> Option<IsfStrings> {
    let start = s.find("/*")?;
    let end = s.find("*/")?;
    Some(IsfStrings {
        meta: &s[start + 2..end],
        code: &s[end + 2..s.len()],
    })
}

#[derive(Deserialize, PartialEq, Debug)]
#[allow(non_snake_case)] // Field names need to match the ISF spec
pub struct Meta {
    pub ISFVSN: Option<String>, // TODO assert that we only support version 2.0
    pub VSN: Option<String>,
    pub DESCRIPTION: Option<String>,
    pub CATEGORIES: Vec<String>,
}

fn parse_meta(json: &str) -> Meta {
    serde_json::from_str::<Meta>(json).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test() {
        let isf_text = r#"/*
{
  "DESCRIPTION" : "Test"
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
            r#"{"DESCRIPTION":"Test"}"#
        );
        assert_eq!(
            without_whitespace(isf_split.code),
            r#"intbob;voidmain(){returnstuff;}"#
        );

        let meta = parse_meta(isf_split.meta);
        assert_eq!(
            meta,
            Meta {
                ISFVSN: None,
                VSN: None,
                DESCRIPTION: Some("Test".to_owned()),
                CATEGORIES: vec![],
            }
        );
    }

    fn without_whitespace(text: &str) -> String {
        text.chars().filter(|c| !c.is_whitespace()).collect()
    }
}
