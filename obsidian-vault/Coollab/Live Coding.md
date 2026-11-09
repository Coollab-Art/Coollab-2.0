Live coding a shader is a *frontend recompile* like any other graph edit, not a runtime source swap - `109-Baked Shader Source.md` removed the `code` pin (shader source is baked config), so the edit-code path is: editor watches the file / text buffer -> re-runs the frontend compile -> new graph. What's missing to make it good:

- [[Incremental compilation]] so only the edited shader recompiles. A recompile already keeps [[Feedback]] state (`229-State Across Recompiles.md`), but restarts [[Time]] and FrameIndex, so a shader animated by TIME jumps back at every keystroke - decided with the [[Variable]] redesign and [[Pin Semantic]].
- Editor UI to author code live (or lean on the edit-in-VSCode + file-watcher flow, showing the reloaded node's new pins to re-plug manually).
- For ISF / foreign OpenGL-GLSL: the ISF transform pipeline must run at edit time so user-typed GLSL becomes GPU-ready. Raw WGSL needs only the UI.
- Runtime-*generated* shader source (a [[Lua]]/Python node emitting WGSL) is the same story: the generator runs at edit/generate time and triggers a recompile - never a per-frame source pin. Design a dedicated node against a real use case if one appears.
