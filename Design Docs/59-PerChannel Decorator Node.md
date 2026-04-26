# PerChannel Decorator Node

*2026-04-05*

## Context

Many data-processing nodes (FFT, future particle effects, etc.) fundamentally operate on a single channel of data. But audio capture naturally produces multi-channel data (stereo). Rather than having each node manually iterate over channels, we introduced a `PerChannel` decorator node and a single-channel `Buffer` type.

## Data Types

- `RuntimeData::Buffer(Vec<f32>)` — single-channel float buffer, used as intermediate data between nodes inside PerChannel
- `RuntimeData::MultiChannelBuffer(MultiChannelBufferData)` — multi-channel buffer (e.g. stereo audio), used as the input/output of AudioInput and the final texture

## Design: Swap-Input Approach

`RtnPerChannel` owns an inner node (e.g. FFT) and applies it to each channel:

1. Reads the `MultiChannelBuffer` from its input node
2. For each channel: temporarily replaces `ctx.node_outputs[input_idx]` with a `Buffer` containing that channel, calls the inner node, collects the result
3. Restores the original output, returns a reassembled `MultiChannelBuffer`

This works because execution is single-threaded and the original value is always restored.

### Alternatives considered

| Approach                                           | Pros                                                                                 | Cons                                                                                           | Verdict  |
| -------------------------------------------------- | ------------------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------- | -------- |
| **Swap input**                                     | Simple, inner node state (FFT planner) reused across channels, no new infrastructure | Temporarily mutates shared state                                                               | Chosen   |
| **Full subgraph** (like Switcher)                  | Clean isolation                                                                      | Heavy for single-node case, subgraph has its own caches/topo-sort, inner node state not reused | Rejected |
| **Helper function** (`apply_per_channel(data, f)`) | Minimal abstraction                                                                  | Each node must remember to use it, no composability at graph level                             | Rejected |
| **Two data types with implicit conversion**        | Clean type-level distinction                                                         | Adds type system complexity, conversion overhead                                               | Rejected |

## Future: Pure Node Inputs

The swap-input approach is a workaround for the fact that nodes read their inputs from `ctx.node_outputs[index]` rather than receiving them explicitly. A future refactor could make all RuntimeNodes receive their inputs as `execute(inputs: &[&RuntimeData], ctx)`, which would:
- Make PerChannel trivial (just pass the channel data directly)
- Enable subgraph input pins (e.g. a Transition subgraph in the Switcher receiving 2 images + a percentage)
- Potentially resolve the ExecutionContext/SharedContext split

RenderPass already declares all its deps in `nodes_we_depend_on()` so this is feasible. See the "Future idea" section in the ISF Audio Support plan.
