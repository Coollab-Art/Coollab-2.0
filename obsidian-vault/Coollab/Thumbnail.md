For [[Nodes]], and [[Scene]].

- [ ] For the [[Image Switcher (Launchpad Node)]] scenes, the thumbnail should be a screenshot of the UI (a grid with all the thumbnails of the other scenes)
- [ ] Right-click on a scene -> "Regenerate thumbnail" (or do they live refresh regularly? E.g. when we save the scene?)
- ISF Modifier/Transition thumbnails need sensible default input images, not magenta. The [[Linker]]'s `finalize_for_runtime` magenta-fills any unwired pin as a debug signal - fine for live editing where missing wires are bugs, wrong for previewing a Modifier in isolation. A Modifier that does color grading wants a test-color-pattern image; a spatial-distortion Modifier wants a grid of white lines; etc. Probably a `FallbackImageBank` keyed by an ISF-category hint, passed into a thumbnail-specific finalizer that replaces `finalize_for_runtime` for the preview case. Lands alongside whatever editor flow actually generates previews. See `71-Compiled Module and Linker.md`.
- Automatic thumbnails stay in the local cache and only a pinned one is shared (`208-Project Assets.md`). Still to define: the per-category rules (frame 0 with default parameters, a transition at its midpoint between two test images, a post-process on a test image), the same for ISF and custom scenes.
- Scenes with state (feedback, trails, particles) are empty at frame 0: a rule must be able to ask for a warm-up of N frames.
- Today only a Switcher's cells show thumbnails (the editor's `Thumbnails` service: a generator's image at 1 s, rendered in a task, kept on the GPU, see [371-Switcher Scene](../../post-mortems/371-Switcher%20Scene.md)). Next: the [[Nodes Menu, Categories]] and the pick dropdowns, extending that service. It needs
	- library entries the project has not copied, compiled as they are
	- a disk cache keyed by the entry's version, so a session does not compile ~150 scenes again (`directories.rs` already plans the folder)
	- a budget on how many compile at once
- Effects (a thumbnail needs an image to apply them to) and a thumbnail per clip (its own values, not its scene's defaults) are the rest of this note's design
- Live cells in a Switcher: the clip's own image (the shown clip's frame, a hidden clip's last one) at no render cost, instead of its scene's thumbnail; see [[Image Switcher (Launchpad Node)]]
