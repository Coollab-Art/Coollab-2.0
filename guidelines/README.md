# Coding guidelines

`GENERAL.md` is always-on (`@`-imported by `AGENTS.md`, refreshed with `/reload-guidelines`). The other area files are on-demand deep-dives - read the relevant one before working in that area:

- `ir-architecture.md` - compiler / IR / graph
- `runtime.md` - runtime package (GPU, video, execution, output)
- `glsl.md` - shader compilation
- `editor.md` - the `editor` app (egui/winit UI, docking, node graph)
- `testing.md` - the `tests` app: TDD workflow, shaping a test, reference-image rules
- `build-ci.md` - build tooling / CI
- `tasks.md` - the `tasks` package and everything that completes later
- `profiling.md` - timing scopes, recording them, sampling
- `library.md` - writing the entries Coollab ships

`comments.md` is a different flavor: cross-cutting detailed comment-quality rules, applied strictly by `/code-review` and `/dev-doc` rather than read before coding.

New rules and gotchas are added via `/learnings`, which routes each one to the right file.

## Where each fact lives

Every fact has one home, chosen by its kind; every other place links to it instead of restating it.

| Kind                                                                                      | Home                                                                                                      |
| ----------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------- |
| A rule for writing code, spanning many files                                              | `guidelines/` - `GENERAL.md` when tasks in several areas need it, the area file otherwise (`/learnings`)  |
| Surprising behavior of external code (a library, a tool, the OS)                          | a `## Gotchas` section in `guidelines/` (`/learnings`)                                                    |
| What a crate or type is, how it works, an invariant it owns                               | the `//!` / `///` on that crate or type - ideally enforced by its types (`/dev-doc`)                      |
| An invariant our own type owns, but broken in new code elsewhere (a new texture write path) | a one-line gotcha pointing at the owner, which holds the full statement                                 |
| Why we chose it, the alternatives we rejected                                             | a post-mortem once implemented (`/post-mortem`), a vault plan until then                                  |
| An idea, open question, future work                                                       | the Obsidian vault (`/obsidian-note`), or an inline `// TODO` when tied to one spot                       |

A gotcha earns its place only when hitting it without the entry costs real time or damage: the failure is silent, its symptom points away from the cause, the obvious fix is wrong, or the mistake destroys something. When the error message names the cause and the fix is the first thing anyone would try, write nothing.

A guideline or gotcha entry is the trigger, the rule and a citation. How it was discovered, source line numbers and the reasoning belong to its post-mortem, or nowhere.
