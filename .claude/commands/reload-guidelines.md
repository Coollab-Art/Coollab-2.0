---
description: Re-read the coding guidelines in full to refresh the coding rules and gotchas before writing code (useful when context has grown long).
---

Read [guidelines/0-main-guidelines.md](../../guidelines/0-main-guidelines.md) in full, top to bottom - every rule and gotcha, not a skim.

If the current work touches a specific subsystem, also read the matching on-demand deep-dive:
- [guidelines/1-ir-architecture.md](../../guidelines/1-ir-architecture.md) - compiler / IR / graph
- [guidelines/2-runtime.md](../../guidelines/2-runtime.md) - runtime package (GPU, video, execution, output)
- [guidelines/3-glsl.md](../../guidelines/3-glsl.md) - shader compilation
- [guidelines/5-build-ci.md](../../guidelines/5-build-ci.md) - build tooling / CI

Then, in one or two sentences, confirm to the user that the guidelines are refreshed and name the rules most relevant to whatever we're currently working on, so it's clear they're loaded.
