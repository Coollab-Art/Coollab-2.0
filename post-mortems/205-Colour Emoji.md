# Colour Emoji

*2026 October 18*

*Superseded by egui 0.37's colour glyphs - epaint draws COLR, sbix and CBDT glyphs itself, behind its `color_fonts` feature, which the editor turns on. The paint-over (`color_emoji.rs`) and the `skrifa` and `harfrust` dependencies are removed; Noto Color Emoji stays one of the editor's fonts (`theme.rs`), now drawn by epaint - in its COLRv1 version (5 MB), since epaint renders vector colour glyphs too (with `vello_cpu`), which the rejection of COLRv1 below no longer holds against.*

The bug report block reads "🙏🙏🙏 Please report this bug", and egui drew the hands as a white outline: epaint renders every glyph as a white path (skrifa outlines), so it has no colour emoji at all - no COLR, no sbix, no CBDT. The user asked for it to be generic, so that every emoji renders properly, not only that one. Noto Color Emoji (OFL-1.1, the CBDT version, 10.7 MB) is now one of egui's fonts, after the primary one in every family. It has bitmaps and no outlines, so egui lays an emoji out at its width - epaint shapes with harfrust, so a flag, a skin tone or a ZWJ family is one glyph followed by zero-width continuations - and draws nothing there. Before tessellation, `color_emoji.rs` walks every text shape of the frame, finds the blank glyphs that font left, shapes their cluster again to find the glyph, and paints its PNG bitmap over it.

## Alternatives considered

**Painting over egui's text, vs. an emoji label widget.** `egui-twemoji` exists, the user's first guess, and its approach was the plan: an `EmojiLabel` that splits the text and draws each emoji as an image. It targets egui 0.33 (we are on 0.36), and above all it is a widget: emoji show only where we call it, never in a button, a menu, a window title or a plain label. Painting over every text shape needs no widget at all, and the text stays real text: selecting and copying it gives the emoji back.

**A bitmap font, vs. colour glyphs in epaint.** Teaching epaint to draw colour glyphs is the fully general fix - text edits and rotated text included - but it means forking egui or a large upstream pull request with no guarantee it lands. The paint-over leaves egui untouched, and costs a walk over the frame's text shapes, which skips at once every glyph that has ink.

**Noto Color Emoji's CBDT bitmaps, vs. Twemoji's images or the COLRv1 font.** Twemoji's images are CC-BY-4.0, which the license allowlist does not have. Noto's COLRv1 version is half the size (5 MB), but it is vector: we would need a rasterizer for its gradients and compositing. The CBDT bitmaps are PNGs that `image` already decodes. Its OFL notice ships with every release (`release-build.yml`).

**skrifa 0.44 and harfrust 0.12, vs. their latest versions.** The guidelines ask for the latest version of a new dependency; these are the ones epaint itself uses, so no second copy of the font crates is built, and the font is read the same way egui reads it.
