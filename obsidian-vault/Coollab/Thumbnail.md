For [[Nodes]], and [[Scene]].

- [ ] For the [[Image Switcher (Launchpad Node)]] scenes, the thumbnail should be a screenshot of the UI (a grid with all the thumbnails of the other scenes)
- [ ] Right-click on a scene -> "Regenerate thumbnail" (or do they live refresh regularly? E.g. when we save the scene?)
- ISF Modifier/Transition thumbnails need sensible default input images, not magenta. The [[Linker]]'s `finalize_for_runtime` magenta-fills any unwired pin as a debug signal — fine for live editing where missing wires are bugs, wrong for previewing a Modifier in isolation. A Modifier that does color grading wants a test-color-pattern image; a spatial-distortion Modifier wants a grid of white lines; etc. Probably a `FallbackImageBank` keyed by an ISF-category hint, passed into a thumbnail-specific finalizer that replaces `finalize_for_runtime` for the preview case. Lands alongside whatever editor flow actually generates previews. See `71-Compiled Module and Linker.md`.

## Generating them with effect-preview

`packages/effect-preview` is the machinery (`169-Effect Previews.md`) - it works out on its own whether an effect moves and hands back a still or a frame sequence. What is left is the feature it was built for:

- Auto-generate a thumbnail for every effect in the node library, and decide when they regenerate (on import? on save? a manual "regenerate" like the scene one above?).
- The magenta-fallback problem above is the blocker for Modifier/Transition thumbnails. `effect-preview`'s CLI sidesteps it by taking `--image pin=path` explicitly, so the editor needs the same policy decision - a [[FallbackImageBank]] or equivalent - before it can drive this unattended.
- Decide whether `--ping-pong` should default on for transitions once thumbnails are generated in bulk. It is opt-in today because a forward-running generator preview is the commoner case, but a transition that snaps back rather than easing reads worse, so the bulk generator will probably want it for every Transition.
