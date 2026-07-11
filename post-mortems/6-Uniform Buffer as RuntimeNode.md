# Uniform Buffer as a RuntimeNode

*2026 February 28*

*Superseded by [85-IrGraph and OpList.md](85-IrGraph%20and%20OpList.md) - describes the old RuntimeNode model, replaced by the IrGraph -> OpSequence pipeline.*

## Problem

`RtnFullscreenShader` was recreating the entire uniform buffer (GPU allocation + data upload + bind group) from scratch every frame. This is wasteful when most uniforms don't change between frames.

## Chosen Approach: RtnUniformBuffer RuntimeNode

Extract the uniform buffer into its own `RtnUniformBuffer` RuntimeNode.

> "I was thinking that maybe it could be a separate RuntimeNode that creates this buffer? Since it's really the same system of tracking dependencies, managing an output data, etc. This would be our first use case of persistent output, since when one Variable changes, we want to keep the old buffer and only update a small part of it"

The uniform buffer has the same lifecycle as any other node: it has dependencies (variables, render size), produces output data (a GPU buffer), and benefits from version-based caching. Making it a RuntimeNode means:

1. **Version-based caching**: Skip execution entirely when no variables changed (e.g., time is paused and user isn't interacting)
2. **Persistent GPU buffer**: The buffer is allocated once and reused across frames (stored as `&mut self` state on the node)
3. **Partial updates**: Per-uniform version tracking writes only the bytes that actually changed
4. **Compiler optimization path**: The compiler controls how uniforms are split into buffers

### Execution flow

**Nothing changed** (time paused, no interaction):
- `RtnUniformBuffer.version()` -> hash matches cache -> skip
- `RtnFullscreenShader.version()` -> hash matches -> skip
- Zero GPU work

**One variable changed** (user moved a slider):
- `RtnUniformBuffer.version()` -> hash differs -> execute
- Execute: compare per-uniform versions, `write_buffer` only the ~4 changed bytes
- `RtnFullscreenShader.version()` -> buffer node version changed -> execute
- Shader creates bind group from the (reused) buffer, renders

## Alternatives Considered

### Where to put persistent state (buffer + version snapshot)

| Approach                                                   | Pros                                   | Cons                                                                                                                                    | Why not                    |
| ---------------------------------------------------------- | -------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------- | -------------------------- |
| **`execute(&mut self)` - node owns its state (chosen)**    | Clean, direct, no wrapper types needed | Borrow checker challenges in the runtime loop (see below)                                                                               | Worth solving              |
| `previous_output: Option<RuntimeData>` in ExecutionContext | No trait change, works with `&self`    | Doesn't generalize well (Feedback node with 10-frame history?). Forces version snapshot into `RuntimeData` output struct ("a bit ugly") | Too narrow                 |
| Interior mutability (`RefCell` / `Mutex`)                  | No trait change                        | Runtime cost, panics at runtime instead of compile time, hides mutability                                                               | Against project philosophy |

### Borrow checker solution for `execute(&mut self)`

The runtime loop borrows `self.graph` immutably for iteration + version checks, conflicting with `&mut node` for execution.

Solution (three parts):
1. **Clone `execution_order`** before the loop - tiny `Vec<NodeIndex>`, releases the immutable borrow
2. **Split borrow method**: `node_mut_with_id_map()` returns `(&mut dyn RuntimeNode, &HashMap<RuntimeNodeId, NodeIndex>)` from disjoint struct fields
3. **Two-phase loop**: phase 1 does all immutable reads (version check, kind, flush decision) in a scoped block, phase 2 does mutable execution after the block ends

### Partial updates vs full rebuild

> "When a single variable changes, we shouldn't rebuild the whole buffer but just the few bytes that changed. This means we need to know exactly which of the dependencies changed."

The node stores a `Vec<u64>` of per-uniform version snapshots. On each execute, it compares current versions against the snapshot and only calls `queue.write_buffer()` for the uniforms whose version changed. First-time creation uses `create_buffer_init` with the full buffer contents.
