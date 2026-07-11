# Coding guidelines

`0-main-guidelines.md` is always-on (`@`-imported by `AGENTS.md`, refreshed with `/reload-guidelines`). The numbered area files are on-demand deep-dives - read the relevant one before working in that area:

- `1-ir-architecture.md` - compiler / IR / graph
- `2-runtime.md` - runtime package (GPU, video, execution, output)
- `3-glsl.md` - shader compilation
- `5-build-ci.md` - build tooling / CI

`4-comments.md` is a different flavor: cross-cutting detailed comment-quality rules, applied strictly by `/code-review` and `/dev-doc` rather than read before coding.

New rules and gotchas are added via `/learnings`, which routes each one to the right file.
