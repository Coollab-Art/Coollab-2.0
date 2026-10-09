Debug tools still to add on top of the Debug Options system (`185-Debug Options.md`). See also [[Error Logging]], [[MCP]], [[Command]].

- Log ring buffer + a command to read it, so Claude can read the editor's logs over [[MCP]]. Today it only sees the stdout of an editor it launched itself, which makes every "log when X" option useless to it on the user's editor
- Profiler window: `puffin` + `puffin_egui`, one `Window` option
- Gallery of our own widgets (v1 had one for the variable widgets); egui's own are already covered by `egui_demo_lib`
- Undo history viewer, and a log of the commands run (the `GET /events` stream, shown in-app)
- IrGraph export to DOT, previewed in-app. Needs the compiler to declare its own options: the two `TODO(ISF) debug option to print the graph` in `compiler/src/isf/compile.rs` and `compiler/src/shadertoy/mod.rs` wait for it
- Options declared by `compiler` and `runtime`, chained into the editor's `all_options()`
- Fault injection: a fake compile error, a lost GPU device - to exercise the error UI (a slow or failing dummy task exists: `tasks.start_dummy`)
- "Copy system info" button for bug reports: build, OS, GPU adapter, the debug options that are on. Pairs with the "Report bug" button in [[Roadmap Dev]]
- Options are process-wide atomics, so two editors in one process share them: `TestEditor` runs one editor at a time behind a lock, and `EditorState::new` switches every option off before loading its own file (`194-Editor UI Tests.md`). Per-editor options would lift that, at the cost of plumbing to the deep readers in `compiler` and `runtime` - worth it once something runs two editors for real (a [[Headless]] server, the [[Coollab Player]] next to the [[Editor]])?
