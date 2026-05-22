Sandboxed sketch language node ([[CPU Nodes|Lua or Rhai]]) drawing via Processing/p5-style primitives backed by a Coollab-native wgpu batcher. `RtnSketch` (`NodeKind::Gpu`), output `ImageData::from_gpu`. See [[Processing or p5 integration]], [[libprocessing]].

L5 source compatibility is not a goal - "familiar API" (function names that mirror Processing/p5 closely enough that L5 sketches port with light edits) is sufficient.

L5 / Love2D / Bevy embedding all rejected as dependencies in [[67-Python and Lua Nodes]] (PM): they own the main loop, don't expose textures cleanly, and either bundle a graphics runtime per platform or pull in ECS/scheduler we don't want. We reimplement on our existing wgpu stack instead.

[[libprocessing]] (Rust + Bevy + wgpu) is useful as **reference code** for individual primitives - geometry tessellation, bezier evaluation, text layout - even though we can't depend on it. Revisit dependency status if it matures and offers a non-Bevy embed path?

## Followups from [67-Python and Lua Nodes](../../post-mortems/67-Python%20and%20Lua%20Nodes.md)

### Phase 1 - Lua/Rhai sketch nodes (no upstream work)

- Spike both `mlua` (Lua / LuaJIT) and Rhai with a minimal node and pick a winner. Write a tiny `circle(x, y, r)` node in each, compare ergonomics and per-frame call overhead with ~1000 draw calls. Document outcome in a follow-up post-mortem.

	|  | mlua (Lua / LuaJIT) | Rhai |
	|---|---|---|
	| Familiarity for creative coders | Higher (Processing/p5 audience) | Lower |
	| Embedding ergonomics | C FFI under the hood; mature | Pure Rust; simpler |
	| Sandboxing | `set_safeenv` / custom env | Built-in primitives, stronger |
	| Per-call overhead | LuaJIT very fast | Slower than LuaJIT, fine for 60fps |
	| Binary size | LuaJIT ~1.5 MB | Pure Rust, smaller |
	| Already named in [[CPU Nodes]] | - | Yes |
- Implement a 2D immediate-mode batcher in Rust on top of wgpu, producing into a `PooledTexture`. Reference [[libprocessing]] for individual primitive implementations.
- Define the smallest viable Processing API surface: `setup`/`draw`, `background`, `fill`, `stroke`, `noStroke`/`noFill`, `circle`, `ellipse`, `rect`, `line`, `triangle`, `point`, `width`/`height`, `frameCount`. Add transforms (`translate`/`rotate`/`scale`/`pushMatrix`/`popMatrix`), text, image blitting, bezier curves in a follow-up.
- Image inputs come in as a script-side userdata that `image(input, x, y)` blits via `as_gpu_texture` - no readback in the chain.
- Editor: load `.lua` / `.rhai` files as user nodes; surface script errors through the existing `Result` channel.

### Open questions
- Sketch sandboxing scope - what exactly do we forbid (filesystem, network, infinite loops, `os.exit`)? Decide before shipping marketplace nodes ([[Marketplace node verification]]).
