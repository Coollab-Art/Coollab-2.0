# RuntimeNode Labels and execute() -> Result

*2026 March 3*

*Superseded by [85-IrGraph and OpList.md](85-IrGraph%20and%20OpList.md) - describes the old RuntimeNode/RuntimeGraphDesc model, replaced by the IrGraph -> OpSequence pipeline.*

## Context

RuntimeNodes had no label or identifying information, making debugging and GPU profiling difficult. Additionally, `execute()` returned `RuntimeData` directly, forcing nodes to `.unwrap()` or `.expect()` on errors.

## Decisions

### 1. Label on the RuntimeNode trait, not on RuntimeGraph

**Chosen**: `label(&self) -> &str` method on the `RuntimeNode` trait. Each concrete node stores a `String` label.

**Alternative considered**: Store labels in `RuntimeGraph` alongside nodes (e.g. in the `nodes` tuple of `RuntimeGraphDesc`). Rejected because having the label on the node itself is more natural - the node can use it for GPU resource labeling (`wgpu::TextureDescriptor::label`), error messages, and tracing spans without needing external context.

### 2. label() returns &str, not Option<&str>

Every node always has a label. When the desc provides no label, the node uses a type-based default (e.g. `"FullscreenShader"`, `"LoadImage (file.png)"`). This makes sure we always have at least a bit of info.

### 3. Label format: always include the type default + optional desc label

Format: `"{TypeDefault} {desc_label}"` when desc label present, just `"{TypeDefault}"` otherwise. Examples:
- `FullscreenShader 'Bloom' Pass 0 (bufferA)`
- `LoadImage (testpattern-1.png) IMPORTED image 'noise'`
- `UniformBuffer Uniforms (Bloom)`
- `Transparent`

**Alternative considered**: Use `desc.label.unwrap_or(default)` - either the desc label OR the default. Rejected: the type name is always useful for debugging, it tells you what kind of node it is at a glance.

### 4. Labels live in desc structs, not in a parallel field

`label: Option<String>` on each desc struct (`RtnFullscreenShaderDesc`, `RtnLoadImageDesc`, etc.) rather than a separate field in `RuntimeGraphDesc::nodes`.

Consequence: `Transparent` changed from a unit variant to `Transparent(RtnTransparentDesc)` to hold the label.

### 5. Error context added by the Runtime, not by individual nodes

The runtime loop wraps execute errors: `Operation "{label}" failed: {error}`. Nodes don't include their own label in errors. "Operation" rather than "Node" because it's clearer for end users.

### 6. execute() now returns a Result

Nodes propagate errors via `?` instead of `.unwrap()` / `.expect()`. The runtime loop adds the node label as error context.

### 8. ISF name formatting in labels

- **FullscreenShader**: ISF name first, in single quotes: `'game_of_life.fs' Pass 0 (lastData)`
- **Other nodes** (UBO, resources, images): ISF name last, in parentheses: `Uniforms (game_of_life.fs)`, `lastData (game_of_life.fs)`

Single quotes for the ISF name in shader labels because it can contain spaces and is the primary identifier. Parentheses for secondary context elsewhere.

### 9. GPU resource labels

- Pool textures: `PooledTexture {index}` (wgpu texture label)
- Render passes: use the FullscreenShader node label
- Uniform buffers: use the UniformBuffer node label
- PingPongTextureDesc: has its own `label: Option<String>` for debug print
