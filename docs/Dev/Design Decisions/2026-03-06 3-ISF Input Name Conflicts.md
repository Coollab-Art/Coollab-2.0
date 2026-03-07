# ISF Input Name Conflicts

Superseded by [2026-03-07 1-Unnamed UBO for ISF Inputs](2026-03-07%201-Unnamed%20UBO%20for%20ISF%20Inputs.md), which chose option B instead of option C.

ISF input variables like `angle` or `freq` are common names that may also be used as function parameter names in the shader (e.g. `rot2d(float angle)`). The compiler maps ISF inputs to a UBO and needs to make them accessible in the shader code.

### Alternatives considered

**A. `#define name (_coollab_ubo.name)`** (original, broken)
`#define` is scope-blind: it replaces ALL occurrences of the name, including in function parameter declarations like `float angle`, turning it into `float (_coollab_ubo.angle)`.

**B. Unnamed uniform block** (no instance name, members at global scope)
UBO members become global names directly, and GLSL scoping handles shadowing naturally. Zero overhead.
- Con: Bool inputs still need `#define` (UBO stores `uint`, shader expects `bool`)
- Con: Uncertain naga support for unnamed blocks

**C. Global variables initialized in a `main()` wrapper** (chosen)
Declare ISF inputs as GLSL global variables, rename the user's `main` to `_isf_user_main`, and generate a wrapper `main()` that initializes globals from the UBO then calls `_isf_user_main()`. GLSL scoping naturally handles shadowing: `rot2d(float angle)` declares a local parameter that shadows the global.
- Pro: Works for all types uniformly, including bools (`bool warp = _coollab_ubo.warp != 0u;`)
- Pro: Guaranteed naga compatibility (standard GLSL)
- Pro: Reuses the main-wrapping pattern already used for vertex shaders
- Con: Copies each uniform into a global variable at the start of every invocation. Negligible cost in practice (a few register assignments per fragment, dwarfed by actual shader work)

### Decision

Chose **C**. Uniform handling for all types, no naga uncertainty, negligible perf cost.
