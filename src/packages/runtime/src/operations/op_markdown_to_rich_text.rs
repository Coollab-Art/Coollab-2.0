use crate::prelude::*;
use values::prelude::{RichChar, RichTextValue, Value};

#[derive(Debug, Clone)]
pub struct OpMarkdownToRichTextDesc {
    pub label: Option<String>,
    pub text: InputPin<String>,
    pub font_size: InputPin<f32>,
    pub font_unit: InputPin<String>,
    pub color: InputPin<crate::prelude::Data>,
}

impl OpMarkdownToRichTextDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.text.from, self.font_size.from, self.font_unit.from, self.color.from]
    }
}

#[derive(Debug)]
pub struct OpMarkdownToRichText {
    desc: OpMarkdownToRichTextDesc,
}

impl OpMarkdownToRichText {
    pub fn new(desc: &OpMarkdownToRichTextDesc) -> Self {
        Self { desc: desc.clone() }
    }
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
fn parse_inline_markdown(input: &str, font_size: f32, font_unit: values::prelude::FontUnit, color: [f32; 4]) -> Vec<RichChar> {
    let chars: Vec<char> = input.chars().collect();
    let len = chars.len();
    let mut result = Vec::with_capacity(len);
    let mut i = 0;
    let mut bold = false;
    let mut italic = false;

    while i < len {
        let ch = chars[i];

        // Check for `*` or `_` delimiter sequences.
        if ch == '*' || ch == '_' {
            let delimiter = ch;
            let run_start = i;
            while i < len && chars[i] == delimiter {
                i += 1;
            }
            let run_len = i - run_start;

            match run_len {
                1 => italic = !italic,
                2 => bold = !bold,
                n if n >= 3 => {
                    bold = !bold;
                    italic = !italic;
                }
                _ => {} // 0 - unreachable
            }
            continue;
        }

        result.push(RichChar {
            character: ch,
            bold,
            italic,
            font_size,
            font_unit: font_unit.clone(),
            color,
            translation: [0.0, 0.0],
            scale: [1.0, 1.0],
            rotation: 0.0,
        });
        i += 1;
    }

    result
}

impl Operation for OpMarkdownToRichText {
    fn label(&self) -> &str {
        self.desc.label.as_deref().unwrap_or("MarkdownToRichText")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Data> {
        let text_value = ctx.resolve_value(self.desc.text.from)?;
        let font_size_value = ctx.resolve_value(self.desc.font_size.from)?;
        let font_unit_value = ctx.resolve_value(self.desc.font_unit.from)?;
        let color_value = ctx.resolve_value(self.desc.color.from)?;

        let text = match text_value {
            Value::String(s) => s.0,
            _ => return Err("OpMarkdownToRichText: Expected String input".into()),
        };
        let font_size = match font_size_value {
            Value::Float(f) => f.0,
            _ => return Err("OpMarkdownToRichText: Expected Float input for font_size".into()),
        };
        let font_unit_str = match font_unit_value {
            Value::String(s) => s.0.to_lowercase(),
            _ => return Err("OpMarkdownToRichText: Expected String input for font_unit".into()),
        };
        let font_unit = match font_unit_str.as_str() {
            "vh" => values::prelude::FontUnit::Vh,
            "em" => values::prelude::FontUnit::Em,
            _ => values::prelude::FontUnit::Px,
        };
        let color = match color_value {
            Value::Color(c) => c,
            _ => return Err("OpMarkdownToRichText: Expected Color input".into()),
        };

        let rich_chars = parse_inline_markdown(&text, font_size, font_unit, [color.r, color.g, color.b, color.a]);

        Ok(Data::Value(Value::RichText(RichTextValue(rich_chars))))
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.desc.inputs())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_has_no_formatting() {
        let result = parse_inline_markdown("hello", 48.0, values::prelude::FontUnit::Px, [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(result.len(), 5);
        for rc in &result {
            assert!(!rc.bold);
            assert!(!rc.italic);
        }
    }

    #[test]
    fn bold_markers_toggle_bold() {
        let result = parse_inline_markdown("a**b**c", 48.0, values::prelude::FontUnit::Px, [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(result.len(), 3);
        assert!(!result[0].bold); // 'a'
        assert!(result[1].bold);  // 'b'
        assert!(!result[2].bold); // 'c'
    }

    #[test]
    fn italic_markers_toggle_italic() {
        let result = parse_inline_markdown("a*b*c", 48.0, values::prelude::FontUnit::Px, [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(result.len(), 3);
        assert!(!result[0].italic); // 'a'
        assert!(result[1].italic);  // 'b'
        assert!(!result[2].italic); // 'c'
    }

    #[test]
    fn triple_stars_toggle_both() {
        let result = parse_inline_markdown("a***b***c", 48.0, values::prelude::FontUnit::Px, [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(result.len(), 3);
        assert!(!result[0].bold && !result[0].italic); // 'a'
        assert!(result[1].bold && result[1].italic);   // 'b'
        assert!(!result[2].bold && !result[2].italic); // 'c'
    }

    #[test]
    fn newlines_are_preserved() {
        let result = parse_inline_markdown("a\nb", 48.0, values::prelude::FontUnit::Px, [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(result.len(), 3);
        assert_eq!(result[1].character, '\n');
    }

    #[test]
    fn empty_input_produces_empty_output() {
        let result = parse_inline_markdown("", 48.0, values::prelude::FontUnit::Px, [1.0, 1.0, 1.0, 1.0]);
        assert!(result.is_empty());
    }

    #[test]
    fn underscore_syntax_works() {
        let result = parse_inline_markdown("a__b__c", 48.0, values::prelude::FontUnit::Px, [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(result.len(), 3);
        assert!(result[1].bold);
    }

    #[test]
    fn font_size_and_color_propagate() {
        let result = parse_inline_markdown("ab", 24.0, values::prelude::FontUnit::Px, [0.5, 0.5, 0.5, 1.0]);
        assert_eq!(result[0].font_size, 24.0);
        assert_eq!(result[0].color, [0.5, 0.5, 0.5, 1.0]);
    }
}
