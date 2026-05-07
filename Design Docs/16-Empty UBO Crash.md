# Empty UBO crash

*2026 March 6*

ISFs with no inputs AND no used built-in uniforms (e.g., `FragCoord.fs`) generate `uniform _coollab_UniformBufferObject { }` which naga rejects.

### Alternatives considered

**A. Dummy field**
Add `float _dummy;` when UBO would be empty.
- Pro: Minimal code change
- Con: Wastes a bind group slot and a tiny GPU buffer for nothing

**B. Skip UBO entirely** (chosen)
Don't emit the UBO declaration, don't create the UBO node, don't include it in the bind group.
- Pro: Clean -- no unnecessary GPU resources
- Con: More code changes (conditional UBO in several places)

### Decision

Chose **B**. The user explicitly wanted to "do things right".

### How to determine `has_ubo`

The tricky part: image binding indices in the shader are baked in during processing, but we don't know if the UBO will have fields until all inputs are processed.

Possible solutions:

**Pre-compute by duplicating keyword checks**: Check `contains_keyword` for all builtins + scan INPUTS for non-image entries before processing anything.
- Con: Duplicates the existing `contains_keyword` checks

**Track on ShaderCodeBuilder**: Set a `has_ubo` flag whenever `add_ubo_fields` is called.
- Con: Image binding indices are already baked when we read the flag

**Split the INPUTS loop** (chosen): Process variable inputs first (populates UBO fields), then check `!uniforms.is_empty()`, then process image inputs with the correct binding offset.
- Pro: No duplication, derives `has_ubo` lazily from actual state
- Pro: Processing order doesn't matter semantically (variables and images are independent)

## Empty bind groups

When there's no UBO and no images, group 0 is entirely empty. We considered skipping it and renumbering group 1 to group 0, but decided against it:
- Requires dynamic `set = X` indices in shader code generation
- wgpu accepts empty bind groups without complaint (confirmed by testing)