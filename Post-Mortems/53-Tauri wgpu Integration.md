# Tauri + wgpu Integration

*2026 March 23*

## Context

We explored whether Tauri could support zero-copy wgpu texture display in the UI, since Tauri is used in sibling projects (MapGyver, Chataigne). Coollab needs wgpu textures embedded arbitrarily in the UI (node previews, gradient editors, color ramps), not just one big viewport.

## Conclusion

True zero-copy wgpu texture display inside a Tauri webview is not possible today, and there are no plans from the Tauri team to make it possible. Coollab's Dioxus/Blitz architecture remains the right choice for this use case.

## Why Zero-Copy Is Impossible in Tauri

- **IPC is message-passing only** -- Tauri chose this for security. Shared memory is "neither supported nor planned" ([Discussion #4177](https://github.com/tauri-apps/tauri/discussions/4177))
- **Webview owns its rendering surface** -- WebView2/WebKitGTK/WKWebView composite independently. No API to inject a native texture into the webview's pipeline
- **No off-screen rendering** -- Tauri team confirmed OSR is "not supported and probably won't ever be" because WebView2 lacks it ([Issue #13740](https://github.com/tauri-apps/tauri/issues/13740))

## Workarounds Explored

### 1. wgpu Below, Transparent Webview on Top (Best Available Option)

Render wgpu on the parent window, overlay a transparent webview as a child. The OS compositor layers them -- no pixel copies occur.

- [wry/examples/wgpu.rs](https://github.com/tauri-apps/wry/blob/dev/examples/wgpu.rs) -- official example
- [FabianLars/tauri-v2-wgpu](https://github.com/FabianLars/tauri-v2-wgpu) -- Tauri team member's PoC

**Limitation:** Only works for one big rendering area behind the UI. Can't embed textures at arbitrary locations within the DOM. Also broken on Linux (X11 flickering, Wayland unsupported).

### 2. Webview Below, Multiple Small wgpu Windows on Top

Flip the layering: webview as the base, small borderless wgpu child windows positioned over each preview/texture display.

**Why it doesn't work for Coollab:**

- **Synchronization** -- Scroll, resize, or DOM layout changes require moving/resizing all wgpu windows to match. Any frame of lag causes visible drift
- **Z-order fighting** -- Webview elements (dropdowns, tooltips, modals) render behind the wgpu windows. Hiding/repositioning overlays on overlap is extremely hard to get right
- **Hit testing** -- Mouse events on wgpu windows don't reach the webview. Requires manual event forwarding or click-through windows with custom hit testing
- **Scaling** -- Dozens of tiny OS windows (one per node preview, gradient editor, etc.) is not something window managers are optimized for
- **Linux** -- Still broken

### 3. WebGPU in the Webview

WebGPU is available in WebView2 (Windows) and Safari 26 (macOS). But there is no cross-process texture import -- you can't share a texture between native wgpu and the webview's WebGPU device. Two fully independent GPU contexts with no bridge.

### 4. Platform-Specific Shared Texture Handles

wgpu has been adding shared handle support (D3D11/Vulkan on Windows, DMA-BUF/IOSurface tracked in [wgpu#2320](https://github.com/gfx-rs/wgpu/issues/2320)). But the webview has no API to import these handles, so this only helps between two native GPU contexts.

### 5. GPU Readback + IPC

Read pixels back from GPU, serialize over IPC, upload to a `<canvas>`. ~300ms latency on low-end systems. Not viable for real-time.

### 6. Hardware Video Encoding Stream

NVENC/QSV/VideoToolbox encode -> WebSocket -> `<video>` decode. 1-3 frames latency + compression artifacts. Works everywhere but is lossy and complex.

## Tauri Native Desktop (Verso/Servo)

"Tauri Native Desktop" refers to **tauri-runtime-verso**, an experimental backend that replaces the platform webview with Servo (the Mozilla research browser engine). Despite the "native" name, it is still a browser engine rendering HTML/CSS/JS -- just a different one.

- **Rendering**: Servo uses WebRender (OpenGL) for compositing, not wgpu. Its internal wgpu component is only for the WebGPU web API, not for its own rendering pipeline
- **Still multi-process**: Verso runs as a separate process, same IPC boundary problem as regular Tauri
- **No texture sharing API**: Zero issues, RFCs, or discussions about custom rendering surfaces or wgpu interop
- **Status** (March 2026): "kinda in a limbo" per FabianLars (Tauri maintainer), resource-starved, Servo still lacks full CSS3

Tauri v3 plans include Servo, CEF (Chromium Embedded Framework), and QTWebEngine as alternative backends, but they all share the same architecture: a browser engine in a box. None expose native GPU texture integration.

## Tauri's Official Position

Multi-webview compositing (shipped in v2) + child window overlay is the intended solution. No RFCs or roadmap items for native texture injection, shared surface APIs, or deeper GPU integration.

## Implications

- **Coollab** -- Dioxus/Blitz with `CustomPaintSource` is the right architecture. It renders wgpu textures within the same pipeline as the UI, avoiding all compositor hacks
- **MapGyver/Chataigne** (Tauri+Svelte) -- The child window overlay approach is viable since these apps likely need one main viewport, not dozens of embedded textures
