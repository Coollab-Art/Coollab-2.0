# Built-in Uniform Dependency Analysis

*2026-03-06*

## Context

Every ISF shader got ALL built-in uniforms (TIME, TIMEDELTA, FRAMEINDEX, DATE) added to its UBO, regardless of whether the shader actually uses them. Since TIME changes every frame, this forced every shader to re-render every frame -- even static shaders that only depend on user inputs (sliders, colors).

## Key Decisions

### Strip comments + word-boundary keyword search on raw ISF code

The compiler strips GLSL comments from the fragment and vertex shader code, then checks for each built-in keyword using the existing `contains_keyword()` function (word-boundary aware). Only built-ins that actually appear in the code get added to the UBO.

This runs before the `#define` injection (e.g. `#define TIME _coollab_ubo._isfbuiltin_time`), which is correct: if the shader never mentions `TIME`, the define is dead code and should not be injected.

Both fragment and vertex shader code are checked (concatenated), since all passes share one UBO.

#### Alternatives considered

- **naga IR introspection:** Inspect which UBO fields the compiled module accesses. More precise, but chicken-and-egg: UBO struct must be defined before compilation, so you'd need to compile with all fields then prune and recompile. Too complex for negligible benefit over text search.
- **Regex-based search:** No advantage over `contains_keyword` for fixed string keywords.
- **Post-compilation dead-code elimination:** naga doesn't eliminate unused UBO struct fields. Not viable.

### RENDERSIZE optimization skipped

RENDERSIZE only changes on window resize (rare), unlike TIME which changes every frame. Additionally, RENDERSIZE has implicit uses that make detection tricky:
- The `gl_FragCoord` Y-flip hack always references RENDERSIZE
- `IMG_PIXEL` divides by RENDERSIZE
- The RENDERSIZE UBO is structural (always at group 1 binding 0)

The only scenario helped would be: "shader doesn't use RENDERSIZE, and the window gets resized" -- saving one re-render during a resize. Negligible benefit, medium complexity.

## Notes for Later

- Could extend to ISF INPUT variables too: if a shader declares an input but never uses it, skip adding it to the UBO. Lower priority since user variables change infrequently and it's unlikely that they declared an input and forgot to use it. (Maybe the only case is an INPUT that is just used in a WIDTH expression, but then when that variable changes the RENDERSIZE likely changes so we would rerender anyways)
