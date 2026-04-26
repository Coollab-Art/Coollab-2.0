# Resize Node in RuntimeGraph

*2026-03-15*

## Problem

When an ISF pass specifies a custom render size (e.g. `"WIDTH": "4", "HEIGHT": "4"`), the RuntimeGraph's output node produces an image at that custom size, not at the render size requested by the caller. The output should always match the requested render size.

## Decision

Resize is a **RuntimeGraph node** (`RuntimeNodeDesc::Resize`), injected by the compiler when the output pass has a custom size.

### Why a graph node, not a parameter on render()

Benefits:
- The graph is self-contained: it always outputs an image at the requested render size
- Follows the existing pattern where the compiler handles all high-level transformations
- The runtime stays simple — no special-case resize logic in render()
- Composable: the Resize node can be reused in other graph topologies

### CPU node, not GPU node

The Resize node is `NodeKind::Cpu`. This is because `ImageData::resized()` already handles both GPU and CPU data optimally (GPU resize if data is on GPU, CPU resize if data is only on CPU). Making it a CPU node means it calls `resized()` which creates its own command encoder internally.

**Tradeoff**: This forces a flush of the shared GPU encoder before the Resize node runs. A GPU node using the shared encoder would avoid the flush, but would require duplicating the resize logic (clear + blit + mipmap) and couldn't handle the CPU-only path. This whole CPU Node vs GPU node distinction will need to be improved at some point.

### Injection condition

The compiler injects a Resize node only when the last pass has `WIDTH` or `HEIGHT` set (i.e. `last_pass.WIDTH.is_some() || last_pass.HEIGHT.is_some()`). If both are None, the pass already uses the global render_size and no resize is needed.

### Default placement: Fit

The Resize node defaults to `Fit` placement (preserves aspect ratio, transparent letterboxing) with `Linear` filtering. The placement/filter are stored in the descriptor (`ResizePlacementDesc`/`ResizeFilterDesc`) for future user configurability.

## Future work

- **Encoder sharing**: Rethink the CPU/GPU node distinction so that nodes like Resize can use the shared encoder when doing GPU work, without needing to be classified as either purely CPU or GPU
- **User-configurable placement**: Each scene / high-level node that has a custom render size should have an option in the UI to let the user choose the resize behaviour
