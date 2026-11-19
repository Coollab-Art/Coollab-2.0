use crate::prelude::*;

/// One piece of a parsed template: literal text, or a reference to an input by
/// name.
#[derive(Debug, Clone, PartialEq, Hash)]
pub enum TemplateSegment {
    Literal(String),
    Placeholder(String),
}

/// `{name}` is a placeholder, `{{` and `}}` are literal braces, and anything
/// else is literal text.
///
/// Shared by every DataNode whose input pins are *derived* from a string the user
/// writes - `DtnTextTemplate` and `DtnMathExpression` - so the two can never
/// disagree on what a placeholder looks like. See `160-Placeholder Syntax.md`.
pub fn parse_template(template: &str) -> Result<Vec<TemplateSegment>> {
    let mut segments = Vec::new();
    let mut literal = String::new();
    let mut characters = template.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '{' if characters.peek() == Some(&'{') => {
                characters.next();
                literal.push('{');
            }
            '}' if characters.peek() == Some(&'}') => {
                characters.next();
                literal.push('}');
            }
            '}' => {
                return Err(user_error!("unmatched '}}' in \"{template}\"")
                    .fix("write '}}' for a literal closing brace"));
            }
            '{' => {
                let mut name = String::new();
                let mut is_closed = false;
                for next in characters.by_ref() {
                    if next == '}' {
                        is_closed = true;
                        break;
                    }
                    name.push(next);
                }
                if !is_closed {
                    return Err(user_error!("unclosed '{{' in \"{template}\"").fix(
                        "write '{name}' to reference an input, or '{{' for a literal opening brace",
                    ));
                }
                verify_placeholder_name(&name).with_context(|| format!("in \"{template}\""))?;
                push_literal(&mut literal, &mut segments);
                segments.push(TemplateSegment::Placeholder(name));
            }
            _ => literal.push(character),
        }
    }
    push_literal(&mut literal, &mut segments);
    Ok(segments)
}

/// Flushes the literal accumulated so far, dropping an empty one so two adjacent
/// placeholders don't get an empty segment between them.
fn push_literal(literal: &mut String, segments: &mut Vec<TemplateSegment>) {
    if !literal.is_empty() {
        segments.push(TemplateSegment::Literal(std::mem::take(literal)));
    }
}

/// A template baked against the inputs its DataNode declares: what an op assembles
/// when it runs.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Segment {
    Literal(String),
    /// Index into the op's inputs.
    Input(usize),
}

/// `template` parsed, each placeholder matched to its position in `input_names`.
pub fn bake_template(template: &str, input_names: &[impl AsRef<str>]) -> Result<Vec<Segment>> {
    parse_template(template)?
        .into_iter()
        .map(|segment| match segment {
            TemplateSegment::Literal(literal) => Ok(Segment::Literal(literal)),
            TemplateSegment::Placeholder(name) => input_names
                .iter()
                .position(|input_name| input_name.as_ref() == name)
                .map(Segment::Input)
                .with_internal_context(|| {
                    format!("\"{template}\" references \"{{{name}}}\", which no input is named")
                }),
        })
        .collect()
}

/// Every `{name}` a template references, deduplicated, in order of appearance -
/// which is exactly the input pins the DataNode declares.
///
/// Empty for a malformed template: no sensible pins can be derived from one, and
/// the syntax error is reported when the template is baked into its op, which is
/// where a template's other syntax errors surface too.
pub fn names_used_in_template(template: &str) -> Vec<String> {
    let mut names = Vec::new();
    for segment in parse_template(template).unwrap_or_default() {
        if let TemplateSegment::Placeholder(name) = segment
            && !names.contains(&name)
        {
            names.push(name);
        }
    }
    names
}

/// What to do with a placeholder that has no name of its own.
const NAME_IT: &str = "name it - '{width}' - so it becomes an input pin that keeps its connection when you edit the rest of the template";

/// A placeholder's name is free-form - spaces and punctuation included - because
/// it becomes an input pin's label, and a pin reads better as `{blur amount}`
/// than `{blur_amount}`. A consumer with stricter needs of its own translates
/// rather than restricts (`OpMathExpression`'s `meval_variable`).
///
/// Three spellings are refused: one that names nothing, one that is nothing but
/// digits (reserved, in case positional placeholders ever arrive), and one
/// holding a `{`, which is an unclosed placeholder far more often than a name.
/// See `160-Placeholder Syntax.md`.
fn verify_placeholder_name(name: &str) -> Result<()> {
    if name.is_empty() {
        return Err(unsupported_error!("'{{}}' is a positional placeholder").fix(NAME_IT));
    }
    // Only an *entirely* numeric name is reserved, so `{3d model}` stays a name.
    if name.chars().all(|character| character.is_ascii_digit()) {
        return Err(user_error!(
            "the placeholder '{{{name}}}' is nothing but digits, which we keep reserved for positional placeholders"
        )
        .fix(NAME_IT));
    }
    if name.contains('{') {
        return Err(user_error!("the placeholder '{{{name}}}' contains a '{{'")
            .fix("close the placeholder before opening another, or write '{{' for a literal opening brace"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn literal(text: &str) -> TemplateSegment {
        TemplateSegment::Literal(text.to_owned())
    }
    fn placeholder(name: &str) -> TemplateSegment {
        TemplateSegment::Placeholder(name.to_owned())
    }

    #[test]
    fn literals_and_placeholders_alternate_in_order() {
        assert_eq!(
            parse_template("{width} x {height} px").unwrap(),
            vec![
                placeholder("width"),
                literal(" x "),
                placeholder("height"),
                literal(" px"),
            ]
        );
    }

    #[test]
    fn a_template_can_be_all_literal_or_all_placeholder() {
        assert_eq!(
            parse_template("no placeholders here").unwrap(),
            vec![literal("no placeholders here")]
        );
        assert_eq!(
            parse_template("{value}").unwrap(),
            vec![placeholder("value")]
        );
        assert_eq!(parse_template("").unwrap(), vec![]);
    }

    #[test]
    fn doubled_braces_are_literal_braces() {
        assert_eq!(
            parse_template("{{{value}}}").unwrap(),
            vec![literal("{"), placeholder("value"), literal("}")]
        );
        assert_eq!(parse_template("{{}}").unwrap(), vec![literal("{}")]);
    }

    #[test]
    fn a_name_is_declared_once_however_often_it_is_used() {
        assert_eq!(
            names_used_in_template("{x} + {y} + {x}"),
            vec!["x".to_owned(), "y".to_owned()]
        );
    }

    #[test]
    fn a_malformed_template_declares_no_names() {
        assert!(names_used_in_template("{unclosed").is_empty());
    }

    #[test]
    fn unbalanced_braces_are_rejected() {
        assert!(parse_template("{unclosed").is_err());
        assert!(parse_template("unmatched }").is_err());
    }

    /// A name becomes a pin's label, so it reads as one - the restriction that
    /// matters is on the *consumers* that need an identifier, not here.
    #[test]
    fn a_name_may_hold_spaces_and_punctuation() {
        assert_eq!(
            names_used_in_template("{blur amount} and {time (s)}"),
            vec!["blur amount".to_owned(), "time (s)".to_owned()]
        );
        // Not trimmed: a name is exactly what sits between the braces, so a stray
        // space is visible as a pin label rather than silently normalised away.
        assert_eq!(names_used_in_template("{ x }"), vec![" x ".to_owned()]);
    }

    #[test]
    fn a_placeholder_naming_nothing_is_rejected() {
        assert!(parse_template("{} + {}").is_err());
        // An unclosed placeholder swallows the next one; say so rather than
        // declaring a pin called "a{b".
        assert!(parse_template("{a{b}").is_err());
    }

    /// Reserved in case positional placeholders ever arrive - but only when the
    /// name is *nothing but* digits, or `{3d model}` would be collateral.
    #[test]
    fn an_all_digit_name_is_reserved_and_a_name_merely_starting_with_one_is_not() {
        assert!(parse_template("{0} + {1}").is_err());
        assert!(parse_template("{12}").is_err());
        assert_eq!(
            names_used_in_template("{3d model} and {2fast}"),
            vec!["3d model".to_owned(), "2fast".to_owned()]
        );
    }

    /// Names that would collide once sanitized into identifiers stay distinct
    /// inputs, and a name used twice reads one input.
    #[test]
    fn a_placeholder_bakes_to_the_position_of_its_name() {
        let template = "{blur amount}+{blur_amount}*{blur amount}";
        let names = names_used_in_template(template);
        assert_eq!(
            bake_template(template, &names).unwrap(),
            vec![
                Segment::Input(0),
                Segment::Literal("+".to_owned()),
                Segment::Input(1),
                Segment::Literal("*".to_owned()),
                Segment::Input(0),
            ]
        );
    }

    #[test]
    fn a_placeholder_no_input_is_named_after_is_rejected() {
        assert!(bake_template("{a} + {b}", &["a"]).is_err());
    }
}
