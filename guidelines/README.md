# Coding guidelines

`GENERAL.md` is always-on (`@`-imported by `AGENTS.md`, refreshed with `/reload-guidelines`). The other area files are on-demand deep-dives - read the relevant one before working in that area:

- `ir-architecture.md` - compiler / IR / graph
- `runtime.md` - runtime package (GPU, video, execution, output)
- `glsl.md` - shader compilation
- `editor.md` - the `editor` app (egui/winit UI, docking, node graph)
- `testing.md` - the `tests` app: TDD workflow, shaping a test, reference-image rules
- `build-ci.md` - build tooling / CI
- `tasks.md` - the `tasks` package and everything that completes later

`comments.md` is a different flavor: cross-cutting detailed comment-quality rules, applied strictly by `/code-review` and `/dev-doc` rather than read before coding.

New rules and gotchas are added via `/learnings`, which routes each one to the right file.
