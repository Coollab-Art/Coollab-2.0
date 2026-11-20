Which node the user placed each piece of the compiled graph came from, all the way down: what an error needs to point at the node at fault. See [[Compiler]], [[Error Logging]].

- Today only a *build* error, or a callee's compile error, knows its node: `ui_graph`'s lowering attaches the UiNode's `NodeId` (`runtime::NodeId`, which each `UiNode` of a `UiGraph` carries), and the editor looks it up among its graph's UiNodes. An error from expand, codegen or naga validation names the shader at best (`TODO(Compiler)` in `editor_state/graph.rs`).
- Do it as one piece of work: carry the `NodeId` each `UiNode` holds through `DataGraph` and expand onto every `IrNode` it produced, so any error raised at any phase can attach the UiNode it came from.
- Several broken nodes in one compile: `utils::Error` already has children (`Error::with_children`) for one error per node, each with its own attachment, so every broken node gets its badge. Nothing builds such an error yet.
