# Multi-Window

*2026 March 19*

## Context

Coollab needs multiple windows:
- **UI window**: Node graph, variable editors, message console, etc. Needs full CSS layout (Dioxus + Blitz)
- **Preview window**: Embedded in the UI via `<canvas>` + `CustomPaintSource` (already working)
- **Output windows** (future): Fullscreen on projectors for live performances. One per projector, each potentially on a different monitor with a different refresh rate. These are pure GPU surfaces - no UI, no HTML, no CSS

The problem: neither Dioxus Desktop nor Dioxus Native exposes the underlying event loop for creating raw windows at runtime. And macOS requires the event loop on the main thread, ruling out "just spawn winit on another thread".

## Decision: Own the event loop, host Blitz as a library

We write a thin shell (~500 lines) that owns the winit event loop and manages two kinds of windows:

1. **UI windows** - hosted via Blitz's `View` (which wraps a Dioxus document + Vello renderer)
2. **Output windows** - raw winit windows with a wgpu surface, no UI framework

Both window types live in the same `HashMap<WindowId, Window>` and are dispatched by the same `ApplicationHandler`. The shell replaces Dioxus's `launch()` / `launch_cfg()` - we call Blitz's lower-level APIs directly instead.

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
│       └── OutputWindow? ──> blit latest texture -> surface   │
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

- **UI windows**: forward to `BlitzView::handle_winit_event()`, `poll()`, `redraw()` - same as blitz-shell does today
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

## What we reuse from blitz-shell

Blitz-shell is ~1500 lines. We reuse its core abstractions:

| Component | Lines | Reuse strategy |
|---|---|---|
| `View` (Dioxus doc + renderer) | ~420 | Use directly - this IS the UI window |
| Event conversion (winit -> blitz) | ~600 | Use directly - needed for UI input |
| `ApplicationHandler` structure | ~130 | Rewrite - ours routes to both window types |
| Async waker (EventLoopProxy) | ~90 | Rewrite - extended with our custom events |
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

### Phase 1: Stay on `dioxus_native::launch_cfg()` - DONE
The initial editor-dioxus prototype used `launch_cfg()` with embedded `<canvas>` preview.

### Phase 2: Own the event loop - DONE
- `CoollabApp` wraps `DioxusNativeApplication` and manages output windows
- Main.rs manually sets up event loop, VirtualDom, Document, and window config
- See `48-Wrapping Shell.md` for implementation details and gotchas

### Phase 3: Output windows - DONE (basic)
- `OutputWindow` creates its own wgpu device+surface, holds the shared `Runtime`
- `TextureBlitter` blits rendered texture to the surface
- Rendered directly from `about_to_wait()` (not `request_redraw()` - see `48-Wrapping Shell.md`)

Followups (dynamic create/destroy, triple buffer, per-monitor frame pacing, risks to monitor) are tracked in `Obsidian-Vault/Coollab/Render Output.md`.
