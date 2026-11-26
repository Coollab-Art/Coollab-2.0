Debug tools still to add on top of the Debug Options system (`185-Debug Options.md`). See also [[Error Logging]], [[Bug Report]], [[MCP]], [[Command]].

- Gallery of our own widgets (v1 had one for the variable widgets); egui's own are already covered by `egui_demo_lib`
- Undo history viewer, and a log of the commands run (the `GET /events` stream, shown in-app)
- IrGraph export to DOT, previewed in-app. Needs the scene formats to declare their own options, as `runtime` does (`runtime::debug_options`, chained into the editor's `all_options()`): the `TODO(ISF)` and `TODO(Shadertoy)` "debug option to print the graph" in `scene-formats/isf/src/compile.rs` and `scene-formats/shadertoy/src/lib.rs` wait for it
- Options are process-wide atomics, so two editors in one process share them: `TestEditor` runs one editor at a time behind a lock, and `EditorState::new` switches every option off before loading its own file (`194-Editor UI Tests.md`). Per-editor options would lift that, at the cost of plumbing to the deep readers in `compiler` and `runtime` - worth it once something runs two editors for real (a [[Headless]] server, the [[Coollab Player]] next to the [[Editor]])?
