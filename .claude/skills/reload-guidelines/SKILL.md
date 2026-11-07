---
description: Re-read the coding guidelines in full to refresh the coding rules and gotchas before writing code (useful when context has grown long).
---

Read [guidelines/GENERAL.md](../../../guidelines/GENERAL.md) in full, top to bottom - every rule and gotcha, not a skim.

If the current work touches a specific subsystem, also read the matching on-demand deep-dive:
- [guidelines/ir-architecture.md](../../../guidelines/ir-architecture.md) - compiler / IR / graph
- [guidelines/runtime.md](../../../guidelines/runtime.md) - runtime package (GPU, video, execution, output)
- [guidelines/glsl.md](../../../guidelines/glsl.md) - shader compilation
- [guidelines/build-ci.md](../../../guidelines/build-ci.md) - build tooling / CI

Then, in one or two sentences, confirm to the user that the guidelines are refreshed and name the rules most relevant to whatever we're currently working on, so it's clear they're loaded.
