# Multi-Window Architecture

## Context

Coollab needs multiple windows:
- **UI window**: Node graph, variable editors, message console, etc. Needs full CSS layout (Dioxus + Blitz)
- **Preview window**: Embedded in the UI via `<canvas>` + `CustomPaintSource` (already working)
- **Output windows** (future): Fullscreen on projectors for live performances. One per projector, each potentially on a different monitor with a different refresh rate. These are pure GPU surfaces — no UI, no HTML, no CSS

The problem: neither Dioxus Desktop nor Dioxus Native exposes the underlying event loop for creating raw windows at runtime. And macOS requires the event loop on the main thread, ruling out "just spawn winit on another thread".

## Decision: Own the event loop, host Blitz as a library

We write a thin shell (~500 lines) that owns the winit event loop and manages two kinds of windows:

1. **UI windows** — hosted via Blitz's `View` (which wraps a Dioxus document + Vello renderer)
2. **Output windows** — raw winit windows with a wgpu surface, no UI framework

Both window types live in the same `HashMap<WindowId, Window>` and are dispatched by the same `ApplicationHandler`. The shell replaces Dioxus's `launch()` / `launch_cfg()` — we call Blitz's lower-level APIs directly instead.

## Architecture

```
┌─────────────────────────────────────────────────────────────┐
│                    winit Event Loop                          │
│                  (main thread, all platforms)                │
│                                                             │
│  ApplicationHandler::window_event(window_id, event)         │
│       │                                                     │
│       ├── UIWindow?  ──> blitz View::handle_event()         │
│       │                  View::poll() / View::redraw()      │
│       │                                                     │
│       └── OutputWindow? ──> blit latest texture → surface   │
│                             surface.present()               │
│                                                             │
│  ApplicationHandler::user_event(event)                      │
│       │                                                     │
│       ├── Poll ──> advance Dioxus VirtualDom                │
│       ├── CreateOutputWindow { monitor, config }            │
│       └── CloseOutputWindow { window_id }                   │
└─────────────────────────────────────────────────────────────┘

┌──────────────────────┐    ┌──────────────────────────────┐
│      UI Window       │    │     Output Window (× N)      │
│                      │    │                              │
│  Blitz View          │    │  winit Window (fullscreen)   │
│    Dioxus Document   │    │  wgpu Surface                │
│    Vello Renderer    │    │  TextureBlitter              │
│    <canvas> preview  │    │  latest_texture (shared)     │
│                      │    │  target monitor / refresh    │
└──────────────────────┘    └──────────────────────────────┘

┌──────────────────────────────────────────────────────────────┐
│                     Render Thread                             │
│                                                              │
│  loop {                                                      │
│      runtime.render(size) ──> output texture                 │
│      latest_texture.store(output texture)  // atomic swap    │
│      notify all output windows: request_redraw()             │
│  }                                                           │
└──────────────────────────────────────────────────────────────┘
```

### Window enum

```rust
enum Window {
    UI(BlitzView),         // Dioxus + Vello + embedded <canvas> preview
    Output(OutputWindow),  // raw wgpu surface, no UI
}
```

### Event routing

The `ApplicationHandler` matches on `window_id` to find the `Window`, then dispatches:

- **UI windows**: forward to `BlitzView::handle_winit_event()`, `poll()`, `redraw()` — same as blitz-shell does today
- **Output windows**: on `RedrawRequested`, blit the latest rendered texture to the surface and present

### Output window lifecycle

Output windows are created/destroyed via custom user events sent through `EventLoopProxy`:

```rust
enum AppEvent {
    BlitzPoll,                          // wake Dioxus VirtualDom
    BlitzResourceLoad { ... },          // async resource fetch
    CreateOutput { monitor_id, ... },   // spawn a new output window
    DestroyOutput { window_id },        // close an output window
}
```

The UI (Dioxus components) triggers these by calling a function that sends events through the proxy. The `ApplicationHandler::user_event()` handler creates the winit window + wgpu surface.

## Frame pacing for multiple monitors

### Problem

Each projector/monitor may run at a different refresh rate (e.g. 60Hz, 120Hz, 144Hz). `surface.present()` with vsync blocks until the monitor's next vblank. If we present sequentially, a 60Hz monitor stalls a 120Hz one.

### Solution: Mailbox present mode + render-ahead

1. **Render thread** runs continuously, producing frames into a shared triple buffer (one texture per output configuration, or one shared texture if all outputs show the same content)

2. **Output windows** use `PresentMode::Mailbox` (or `Fifo` if mailbox unavailable):
   - **Mailbox**: present returns immediately, GPU shows the latest frame at next vblank. No tearing, no blocking. The output window just calls `request_redraw()` on a timer matching its target framerate
   - **Fifo** (fallback): present blocks on vsync. In this case each output window's present should happen on its own thread to avoid blocking others

3. **Shared texture access**: The render thread writes to a `Arc<AtomicSwapTexture>` (triple buffer). Each output window reads the latest completed frame independently. No locks on the hot path — just atomic pointer swaps.

### Frame timing

```
Render thread:  [render]──[render]──[render]──[render]──
                    │          │         │         │
Output 1 (60Hz):   ├──blit+present      ├──blit+present
Output 2 (120Hz):  ├──blit+present ├──blit+present ├──blit+present ├──blit+present
```

Each output window independently grabs the latest frame and presents at its own rate. The render thread doesn't know or care about output timing.

## What we reuse from blitz-shell

Blitz-shell is ~1500 lines. We reuse its core abstractions:

| Component | Lines | Reuse strategy |
|---|---|---|
| `View` (Dioxus doc + renderer) | ~420 | Use directly — this IS the UI window |
| Event conversion (winit → blitz) | ~600 | Use directly — needed for UI input |
| `ApplicationHandler` structure | ~130 | Rewrite — ours routes to both window types |
| Async waker (EventLoopProxy) | ~90 | Rewrite — extended with our custom events |
| Resource loading (net) | ~80 | Use directly |

New code we wrote:

| Component | Actual lines |
|---|---|
| `shell.rs` (`CoollabApp` dual dispatch) | ~80 |
| `output_window.rs` (wgpu surface + blit) | ~155 |
| `main.rs` setup (replaces `launch()`) | ~100 |
| **Total** | **~335** |

Simpler than estimated because we wrapped `DioxusNativeApplication` instead of rewriting Blitz internals, and deferred custom events + triple buffer to later.

## Migration path

### Phase 1: Stay on `dioxus_native::launch_cfg()` — DONE
The initial editor-dioxus prototype used `launch_cfg()` with embedded `<canvas>` preview.

### Phase 2: Own the event loop — DONE
- `CoollabApp` wraps `DioxusNativeApplication` and manages output windows
- Main.rs manually sets up event loop, VirtualDom, Document, and window config
- See `Wrapping Shell Implementation.md` for implementation details and gotchas

### Phase 3: Output windows — DONE (basic)
- `OutputWindow` creates its own wgpu device+surface, holds the shared `Runtime`
- `TextureBlitter` blits rendered texture to the surface
- Rendered directly from `about_to_wait()` (not `request_redraw()` — see `Wrapping Shell Implementation.md`)
- TODO: Dynamic creation/destruction via `BlitzShellEvent::Embedder` custom events
- TODO: Triple-buffered shared texture for decoupled render thread

### Phase 4: Per-monitor frame pacing — TODO
- Detect monitor refresh rates
- Implement mailbox present mode with per-window timing
- Fallback to threaded Fifo present for monitors that don't support mailbox

## Risks

- **Blitz API stability**: We depend on Blitz's `View` internals which may change between versions. Mitigation: pin the version, update deliberately
- **macOS event loop**: winit requires main thread on macOS. Our shell runs on main thread, so this is fine. But the render thread must not touch the event loop
- **wgpu device sharing**: One device drives all surfaces (UI + outputs). If one surface errors, it could poison the device. Mitigation: use error scopes, handle device loss gracefully
- **Mailbox present mode availability**: Not all drivers support mailbox. Fallback to Fifo + per-window present threads adds complexity
