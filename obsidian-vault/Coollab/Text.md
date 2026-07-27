- For the frame_history test, the image should be showing the frame_index as text (cf TODO(Text))
- Choose font (new Font data type ? And IrNode that produces it by loading a file ? Or by loading a system font if available, with fallback ?)
- [[IrGraph that does a Live Coding setup.canvas]]: take a String variable (or an OpLoadFileContent), create a shader from it, and also render that text on top of the rendered shader.
	- Syntax highlighting : need an Operation that does that, and that outputs text with color info
	- Add a background behind the text (surligner, eg to make a slightly transparent background behind the text like in Bonzomatic)
	- The frontend will generate all of those IrNodes from one UI thing "Live Coding Setup", with a few options like Shader Source which can be inline string or a file
	- How / When do we trigger recompilation of the shader ? Whenever the file is saved it hot-reloads and updates the shader ? What about the inline string mode ? Recompiling on each character we type is bad. Maybe we need an Event pin to trigger recompiling the shader ? Or rather a control flow node that buffers internally the changes to the string, and actually only outputs the new value when it receives an event. Better a [[Snapshot node]] that when the event triggers capture whatever it has as input, and then always outputs that, until the next snapshot even.

## RichText + Per-Character Animation Architecture

Replace the current `String` input with a `RichText` struct: a flat `Vec<RichChar>` where each character carries both typographic and animation properties (1 span = 1 character). This enables rich text and per-character animation in a single unified model.

### Data model

- `RichChar` holds: `char`, `bold`, `italic`, `font_size`, `color`, `font_path`, `translation` (Vec2), `scale` (Vec2), `rotation` (f32)
- `RichText` is just `Vec<RichChar>`
- Animation properties (`translation`, `scale`, `rotation`) default to identity (0, 1, 0)

### Pipeline

```
[MarkdownToRichText] or [PlainTextToRichText]
        │
        ▼
    RichText
        │
        ├──► [AnimationNode(s)] ── modify per-char translation/scale/rotation/font_size ──► RichText
        │
        ▼
   [ShapeText] ── uses bold/italic/font_size/font_path via cosmic_text set_rich_text (1 span per char, cosmic_text merges identical adjacent spans internally) ──► ShapedText
        │
        ▼
   [GenerateGlyphAtlas]
        │
        ▼
   [RenderText] ── applies per-char translation/scale/rotation at draw time
```

### Key design decisions

- 1 span per character: simple, no index mismatch between typographic and animation data. Memory overhead is negligible for short artistic texts.
- cosmic_text merges adjacent identical spans internally, so passing N 1-char spans with the same attrs costs the same as 1 big span.
- Animation nodes live **before** the layout step. If an animation modifies `font_size`, the layout is recalculated (expected and honest trade-off). If it only modifies `translation`/`scale`/`rotation`, these are applied by the renderer after layout and don't trigger re-layout.
- Actually applying `translation`/`scale`/`rotation` should happen in the renderer only, **after** layout. The layout node ignores these fields. But they travel alongside the typographic data in the same struct for simplicity.
- Conversion nodes (Markdown, plain text, future HTML) are the entry points that produce the initial `RichText`.