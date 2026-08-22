# RichText and Per-Character Animation

*2026 August 21*

*Status: implemented.*

*Recorded after the fact: these decisions were made while the text feature was first built on the `text-implementation` branch, and had been living as a design section in the vault's `Text.md`. They are settled and implemented, so they belong here; the text below preserves the original reasoning rather than re-deriving it.*

Text rendering needed both rich text (per-character styling) and per-character animation. The shape chosen was a single flat model: `RichTextValue` is a `Vec<RichChar>`, where each `RichChar` carries its typographic properties (character, bold, italic, `font_size`, `font_unit`, color) *and* its animation properties (`translation`, `scale`, `rotation`), the latter defaulting to identity. The conversion nodes (`DtnPlainTextToRichText`, `DtnMarkdownToRichText`, a future HTML one) are the entry points that produce it; `DtnAnimateText*` nodes modify it; `DtnShapeText` lays it out; the renderer applies the transforms.

## Alternatives considered

**One span per character, vs. spans covering ranges.** Ranges are how rich text is normally modelled, and they are the obvious memory win, so this is the one to expect re-proposed. It was rejected because two independent things are being carried per character - typographic style *and* animation state - and ranges make those two sets of boundaries drift apart: an animation touching characters 3-7 of a span that runs 0-12 has to split it, and every consumer then has to reconcile two different range partitions. One span per character means there is no index mismatch to reconcile, ever.

The memory objection does not survive contact with the library: **cosmic-text merges adjacent identical spans internally**, so handing it N one-character spans with the same attributes costs what one big span costs. And the texts involved are short artistic strings, not documents.

**Animation nodes before the layout step, vs. after it.** Placing them after shaping would guarantee no re-layout, which is the efficiency argument for it. They sit *before* instead, and the honest cost is accepted: an animation that modifies `font_size` changes the metrics, so the layout is recalculated. An animation that only modifies `translation`/`scale`/`rotation` does not - those fields are ignored by the layout node and applied later - so the common case pays nothing. The gain is that an animation node manipulates the same `RichText` its neighbours do, which is what lets the animate nodes chain (`text_animation_combined` runs fall and rotate over one text) rather than needing a separate post-layout vocabulary.

**Transforms applied only in the renderer, after layout - yet stored on `RichChar` alongside the typographic data.** This looks like the wrong home for them, and the tempting cleanup is to split `RichChar` into a style struct and an animation struct, or to move the transforms onto the shaped output instead. They stay together deliberately: one struct means the animate nodes read and write one type, and the layout step simply ignores three of its fields. The split would buy type-level proof that layout does not read the transforms, at the cost of every producer and consumer handling two parallel collections that must stay index-aligned - which is the same reconciliation problem the one-span-per-character decision above exists to avoid.

Where the transforms are *applied* has since moved: it was the render op, and is now `OpTextMesher`, which bakes them into vertex positions (`164-Text Rendering as IR Nodes.md`). The decision that layout ignores them, and that they ride along on the same struct, is unchanged.
