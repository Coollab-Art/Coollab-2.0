# Wrapping Shell Implementation

## Context

The editor app needs a UI window (Blitz/Vello) plus raw wgpu output windows (preview, projectors). Neither `dioxus_native::launch()` nor `dioxus_native::launch_cfg()` expose the winit event loop for creating additional windows. The multi-window architecture designed in `Multi-Window Architecture.md` planned the approach; this doc covers what was actually implemented and the gotchas discovered.

## Decision: `CoollabApp` wrapping `DioxusNativeApplication`

Rather than replacing Blitz's entire application handler, we wrap it. `CoollabApp` implements `ApplicationHandler` and owns:
- A `DioxusNativeApplication` for the UI window (Blitz/Vello rendering)
- A `HashMap<WindowId, OutputWindow>` for raw wgpu output windows

Window event routing: check if `window_id` belongs to an output window → dispatch there, else forward to `DioxusNativeApplication`. All other `ApplicationHandler` methods (e.g. `can_create_surfaces`, `suspended`, `proxy_wake_up`) are forwarded to `DioxusNativeApplication`.

Output windows are created in `can_create_surfaces()` **before** calling `dioxus_app.can_create_surfaces()`, so the `RUNTIME` global is set before Dioxus components render.

### Alternatives considered

- **Fork blitz-shell**: Modify `BlitzApplication` directly to support output windows. Rejected: fragile maintenance burden, breaks on every Blitz update.
- **Separate process for output windows**: Rejected: complexity, IPC overhead, can't share GPU device.
- **Dioxus Desktop with webview windows**: Tried it — works but no zero-copy GPU rendering, unnecessary overhead for output-only windows.

## Rendering unfocused windows

On Windows, `window.request_redraw()` is silently ignored for unfocused windows. Discovered via `eprintln!` debugging: `about_to_wait` fires correctly in both cases, but `RedrawRequested` never reaches unfocused output windows.

**Fix:** Render output windows directly from `about_to_wait()` instead of going through `request_redraw()`. This is a standard pattern in game/real-time loops — `about_to_wait` is the idiomatic "end of event batch" hook in winit.

**Caveat:** In `Wait` mode (which Blitz sets), `about_to_wait` only fires when some event wakes the loop. Currently works because Blitz/Dioxus activity keeps the loop alive. For guaranteed continuous rendering with zero user input, add a timer thread that pokes the event loop proxy every ~16ms:

```rust
let proxy = event_loop.create_proxy();
std::thread::spawn(move || {
    loop {
        std::thread::sleep(Duration::from_millis(16));
        if proxy.wake_up().is_err() { break; }
    }
});
```

## `DocumentConfig::default()`

We skip setting up `DioxusNativeNetProvider` (private type in dioxus-native) and use `DocumentConfig::default()`. No network provider means net requests won't work, but we only load local files.

## Notes for later

- Add timer thread for guaranteed continuous rendering when idle
- Dynamic output window creation/destruction via `BlitzShellEvent::Embedder` custom events
- Per-monitor frame pacing (Mailbox present mode + per-window timing)
- Triple-buffered shared textures for decoupled render thread
- Blitz CSS Grid layout not fully working (nodes menu squished at larger window sizes) — monitor Blitz progress
