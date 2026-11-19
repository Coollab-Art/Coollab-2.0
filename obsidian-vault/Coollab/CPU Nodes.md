Rhai seems to be a very good candidate for the scripting language:
- Very easy to integrate in Rust
- Pretty performant
- Nice syntax (nicer than lua)
- Can [optimize](https://rhai.rs/book/engine/optimize/index.html) the script
- Nicely sandboxed, safe to run untrusted code

## CPU/GPU node distinction needs improvement

From [[33-Resize Node in RuntimeGraph]] (PM): we marked the Resize node `NodeKind::Cpu` because `ImageData::resized()` already handles both GPU and CPU data optimally, calling its own command encoder internally. Tradeoff: this forces a flush of the shared GPU encoder before Resize runs. A pure GPU node using the shared encoder would avoid the flush but would require duplicating the resize logic (clear + blit + mipmap) and couldn't handle the CPU-only path.

The whole CPU vs GPU node classification feels like a leaky abstraction - rethink at some point. Maybe nodes that "could go either way" (i.e. dispatch on input data location) deserve a third kind, or the encoder should be promoted into a more general resource that any node can opt into?

[[Subgraph]] wrappers (`OpSwitcher`, `OpCall`) hardcode `NodeKind::Gpu`, but a subgraph typically contains both CPU and GPU work internally. The single-kind classification can't honestly describe them. Tried briefly delegating to the inner graph's output node's kind, but that's a poor proxy (the output node alone doesn't tell the parent which encoder transitions the subgraph internally needs). Whichever direction the third-kind / shared-encoder rework takes, subgraph nodes should fall out cleanly.
- A slot could declare where it wants its data, CPU or GPU (an image read by a shader, a column read by a CPU op): the compiler would then know at compile time where each conversion and copy happens, and insert them as ops, rather than leaving them to the runtime's cached forms (`BufferData`'s upload and conversion, `256-Tables as Scenes.md`). Not needed yet: the runtime converts at upload.
