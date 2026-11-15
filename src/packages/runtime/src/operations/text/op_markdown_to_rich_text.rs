use crate::operations::text::rich_text_style::RichTextStyle;
use crate::prelude::*;
use values::prelude::{RichChar, RichTextValue, Value};

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpMarkdownToRichText {
    pub label: Option<String>,
    pub text: InputPin<DtyString>,
    pub font_size: InputPin<DtyFloat>,
    pub font_unit: InputPin<DtyFontUnit>,
    pub color: InputPin<DtyColor>,
}

impl Execute for OpMarkdownToRichText {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let text = ctx.resolve(&self.text)?;
        let style = RichTextStyle::resolve(ctx, &self.font_size, &self.font_unit, &self.color)?;

        let rich_chars = parse_inline_markdown(&text.0, &style);
        Ok(ExecuteOutcome::Ready(vec![Data::Value(Value::RichText(
            RichTextValue(rich_chars),
        ))]))
    }
}

impl OpTraits for OpMarkdownToRichText {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        key_kind: |_| KeyKind::Pure,
        config_key: |op, _| Ok(Key::of(op)),
        call_slots: |_, _| Ok(CallSlots::None),
        predicted_calls: |_, _, _| Ok(PredictedCalls::Known(Vec::new())),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

/// Minimal inline-Markdown parser. Supports:
///   - `**bold**` or `__bold__`
///   - `*italic*` or `_italic_`
///   - `***bold+italic***` or `___bold+italic___`
///
/// No block-level elements (headings, lists, etc.) are handled - those live
/// in the node graph as separate operations. The parser is intentionally
/// simple: it walks the string character-by-character, toggling bold/italic
/// state on `*`/`_` delimiters.
fn parse_inline_markdown(input: &str, style: &RichTextStyle) -> Vec<RichChar> {
    let mut result = Vec::with_capacity(input.len());
    let mut characters = input.chars().peekable();
    let mut bold = false;
    let mut italic = false;

    while let Some(character) = characters.next() {
        // Check for `*` or `_` delimiter sequences.
        if character == '*' || character == '_' {
            let mut run_length = 1;
            while characters.next_if_eq(&character).is_some() {
                run_length += 1;
            }

            match run_length {
                1 => italic = !italic,
                2 => bold = !bold,
                _ => {
                    // 3 or more.
                    bold = !bold;
                    italic = !italic;
                }
            }
            continue;
        }

        result.push(style.rich_char(character, bold, italic));
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use values::prelude::FontUnit;

    fn parse(input: &str) -> Vec<RichChar> {
        let style = RichTextStyle {
            font_size: 48.0,
            font_unit: FontUnit::Px,
            color: [1.0, 1.0, 1.0, 1.0],
        };
        parse_inline_markdown(input, &style)
    }

    #[test]
    fn plain_text_has_no_formatting() {
        let result = parse("hello");
        assert_eq!(result.len(), 5);
        for rc in &result {
            assert!(!rc.bold);
            assert!(!rc.italic);
        }
    }

    #[test]
    fn bold_markers_toggle_bold() {
        let result = parse("a**b**c");
        assert_eq!(result.len(), 3);
        assert!(!result[0].bold); // 'a'
        assert!(result[1].bold); // 'b'
        assert!(!result[2].bold); // 'c'
    }

    #[test]
    fn italic_markers_toggle_italic() {
        let result = parse("a*b*c");
        assert_eq!(result.len(), 3);
        assert!(!result[0].italic); // 'a'
        assert!(result[1].italic); // 'b'
        assert!(!result[2].italic); // 'c'
    }

    #[test]
    fn triple_stars_toggle_both() {
        let result = parse("a***b***c");
        assert_eq!(result.len(), 3);
        assert!(!result[0].bold && !result[0].italic); // 'a'
        assert!(result[1].bold && result[1].italic); // 'b'
        assert!(!result[2].bold && !result[2].italic); // 'c'
    }

    #[test]
    fn newlines_are_preserved() {
        let result = parse("a\nb");
        assert_eq!(result.len(), 3);
        assert_eq!(result[1].character, '\n');
    }

    #[test]
    fn empty_input_produces_empty_output() {
        let result = parse("");
        assert!(result.is_empty());
    }

    #[test]
    fn underscore_syntax_works() {
        let result = parse("a__b__c");
        assert_eq!(result.len(), 3);
        assert!(result[1].bold);
    }
}
