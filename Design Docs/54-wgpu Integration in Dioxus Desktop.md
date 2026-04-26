# wgpu Integration in Dioxus Desktop

*2026-03-23*

## Context

The node-graph-prototype is a Dioxus Desktop (webview) app. We needed to display wgpu textures from the Runtime with zero CPU copy. Must work cross-platform (macOS requires the event loop on the main thread).

We explicitly chose to stay on Dioxus Desktop (webview) rather than switching to dioxus-native (Blitz), because Blitz is not mature enough yet.

## Approach: Dioxus 0.7 custom event handler

Dioxus 0.7 (PR [#3180](https://github.com/DioxusLabs/dioxus/pull/3180)) added two Config APIs that make this possible without a custom shell:

- `Config::with_custom_event_handler(f)` — callback on every event loop iteration, including `MainEventsCleared`. Lets us create and manage raw wgpu windows alongside the Dioxus webview on the **same tao event loop**.
- `Config::with_as_child_window()` + `with_background_color((0,0,0,0))` — makes the webview a child HWND on top of the parent window. wgpu renders to the parent, webview composites on top. Transparent CSS areas show the wgpu content through. This is the "tauri trick".

**Important:** do NOT set `with_transparent(true)` on the tao `WindowBuilder`. That makes the entire window frame transparent (DWM removes the opaque backdrop on Windows), which breaks the title bar and native menu bar. Only `with_background_color((0,0,0,0))` on the Dioxus Config is needed — the webview child window composites transparently on its own.

Note: `Config::with_event_loop()` also exists (lets you provide your own tao event loop), but `UserWindowEvent` is not publicly exported from `dioxus-desktop`, making it impossible to construct the `EventLoop<UserWindowEvent>` from outside the crate. So we use `with_custom_event_handler` instead — the type is inferred from the closure signature.

## Per-window render threads

Each wgpu window (output window, preview surface) gets its own **dedicated render thread**. The thread runs a tight `loop { render(); }` and blocks on `PresentMode::Fifo`, which naturally paces it to the monitor's vsync rate.

### Why not render on the main thread?

On the main thread, Dioxus sets `ControlFlow::Wait` and overrides it every iteration. We can't change it to `Poll`. With `Wait`, the event loop sleeps when there are no events, so continuous rendering requires external wake-ups. We tried `window.request_redraw()`, but on Windows it's silently ignored for unfocused windows.

### Why not `ControlFlow::Poll`?

The control flow is per event loop, not per window. `Poll` would make the Dioxus webview spin continuously too, burning CPU even when idle.

### Thread cost

A thread blocked on Fifo (or any syscall) consumes zero CPU — the OS deschedules it entirely and the hardware thread is freed for other work. The only cost is ~8KB of stack memory. This means you can run as many software threads as hardware threads for actual compute work, and the vsync-blocked render threads don't compete with them.

### Multi-monitor at different refresh rates

With per-window render threads, each thread independently blocks on its own monitor's Fifo rate. A 60Hz output window and a 144Hz output window each run at their native rate without affecting each other or the UI.

If we rendered all windows sequentially on the main thread, the slowest Fifo would block everything — including the Dioxus UI.

### Communication

The main thread sends messages to render threads via `mpsc::channel`:
- `Resize(ImageSize)` — forwarded from tao `WindowEvent::Resized`

The render thread processes messages non-blockingly (`try_recv`) at the top of each frame.

## Shared wgpu device

All windows share a single `wgpu::Instance`, adapter, device, and `Runtime`. This means:
- Textures from the Runtime can be blitted to any surface without cross-device copies
- One TexturePool, one set of GPU resources
- Less GPU memory

The instance, adapter, device, and queue are created once at startup (before any windows exist) with `compatible_surface: None`. Each window creates its own `wgpu::Surface` from the shared instance.

## Alternatives considered

### dioxus-native (Blitz) + CustomPaintSource

Dioxus 0.7 has an official `wgpu-texture` example using `CustomPaintSource` + `use_wgpu()` + `<canvas>` — the exact same pattern as the editor's `preview.rs`. This is the cleanest zero-copy path: the GPU texture is registered directly with Vello's renderer.

- Pro: zero-copy embedded canvas, proven pattern, official example
- Con: requires dioxus-native (Blitz), which is not mature enough for production use
- Con: Blitz may not support SVG (used for connection bezier paths in the node graph)
- Con: Blitz depends on wgpu 27, conflicting with our wgpu 28 workspace

### Background thread with separate event loop

Spawn the wgpu output window on a background thread with its own winit event loop, while the main thread runs `dioxus::launch()`.

- Pro: no changes to Dioxus setup
- Con: on macOS, event loops must run on the main thread — not cross-platform

### Transparent webview overlay with custom shell

Write a full custom shell owning the tao event loop, managing both the wry webview and wgpu rendering manually.

- Pro: maximum control
- Con: requires replicating Dioxus Desktop's internal webview↔DOM bridge (IPC, JavaScript interop, devtools, hot reload). Very complex.
- Not needed: Dioxus 0.7's `with_custom_event_handler` + `with_as_child_window` gives us everything without reimplementing the shell.

## Status and remaining work

### Done
- Upgraded Dioxus 0.6 → 0.7
- Separate output window with dedicated render thread, rendering an ISF shader at vsync
- Shared wgpu device across all windows
- Preview surface scaffolding (wgpu behind transparent webview)

### Done (transparent overlay)
- Transparent overlay ("tauri trick") fully working: `with_as_child_window()` + `with_background_color((0,0,0,0))` makes the webview a transparent child HWND; wgpu renders behind it
- Split layout: opaque node graph (left, `background: #1a1a1a`) + transparent preview panel (right, `background: transparent`)
- The preview render thread renders at the viewport size and blits to the exact preview rect using `TextureBlitter`'s viewport parameter
- The surface is cleared to `TRANSPARENT` each frame so opaque webview areas remain clean
- Viewport rect computed each frame by the render thread from a shared `AtomicU32` (preview width in CSS pixels) + DPI scale factor
- Resizable splitter: delta-based drag (stores start mouse X + start width, computes offset). No JavaScript, no window-width dependency — works across DPI scales and is portable to dioxus-native (Blitz) later
- No position sync via JavaScript/ResizeObserver needed: the render thread reads the atomic each frame

### Notes for later
- **Surface compatibility on multi-GPU systems**: the adapter is chosen with `compatible_surface: None`, which may pick the wrong GPU on systems with integrated + discrete. Should check `surface.get_capabilities(&adapter)` after creating each surface and fall back to a separate device if incompatible.
- **Render thread serialization**: both render threads lock the same `Arc<Mutex<Runtime>>`, so they serialize. In production, consider per-window Runtimes or a lock-free rendering approach.
- **Resize lag on output window**: resize events go main thread → channel → render thread, and the render thread may be blocked on Fifo when the message arrives. Acceptable for now.