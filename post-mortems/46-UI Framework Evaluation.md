# UI Framework Evaluation

*2026 March 19*

*Note: the chosen option (Dioxus/Blitz) was later abandoned in favor of egui (the current `editor` app). The rejection rationale for the other frameworks below remains the enduring value of this file.*

## Context

Coollab 2.0 uses Tauri 2 + Svelte 5 + Rust backend. The main pain points are: excessive IPC serialization between frontend and backend (NodesLibrary, Blackboard, variables), TypeScript/Rust type duplication, and inability to display wgpu textures in arbitrary UI locations (only the main preview uses the zero-copy surface blit trick).

We evaluated every viable Rust UI framework against Coollab's specific requirements.

## Requirements (ranked)

1. Zero-copy wgpu texture display everywhere (node previews, gradients, color ramps) - Critical
2. Complex CSS-like layouts (ImGui felt too limited) - Critical
3. Node graph performance (100s-1000 nodes) - High
4. Custom widgets (gizmos, curve editors, gradient editors) - High
5. Figma-to-code workflow - High (nice-to-have, may have a designer in the future)
6. Plugin/custom node UI via declarative markup (not necessarily HTML) - Medium
7. Accessibility & localization - Medium

## Decision: Dioxus with Blitz (native renderer)

Dioxus Native (Blitz) is the only framework that delivers: CSS Flexbox/Grid layout + zero-copy wgpu textures + shared Rust types + declarative plugin UI.

A Dioxus prototype already exists at `src/apps/editor-dioxus/` proving shared types work.

## Alternatives considered

### Tauri + Svelte (current)
- Pro: Mature ecosystem, full CSS, Tailwind, ARIA for free, best Figma-to-code, Vite hot reload
- Con: IPC serialization pain grows with complexity, TS/Rust type duplication, can never display wgpu textures in arbitrary UI locations
- Why not: The IPC/type-duplication problem is structural and only gets worse

### iced
- Pro: Best zero-copy wgpu integration today (`Shader` widget renders TextureView directly in widget tree), production-proven (Cosmic DE)
- Con: No CSS layout (manual Rust Row/Column/Container), Elm architecture boilerplate for complex interactive UIs, no Figma-to-code tooling, no plugin markup UI
- Why not: Lack of CSS layout is a significant productivity cost for a complex app

### Makepad
- Pro: Exceptional GPU-first performance, hot-reloadable DSL
- Con: Own GPU abstraction (not wgpu) makes texture interop the hardest of any framework, unique DSL with steep learning curve, bus factor (primarily one developer)
- Why not: wgpu interop would require significant rendering architecture changes

### GPUI (Zed's)
- Pro: Highest performance, Taffy flexbox
- Con: Windows support is immature (macOS-first design)
- Why not: Dealbreaker for a Windows-targeting app

### egui
- ~~Con: Same fundamental layout limitations as DearImGui - lateral move~~
- ~~Why not: We left ImGui specifically because of layout limitations~~
- **This assessment was wrong, and egui is what we actually build on** (see the note under the date). egui solves the layout problems ImGui could not, which is precisely why it was chosen over the Dear ImGui Rust bindings; the reactive frameworks above all shared Dioxus' problem, and an immediate-mode GUI was what was actually wanted. The egui-based editor's own library choices are recorded in [172-Editor UI Libraries.md](172-Editor%20UI%20Libraries.md).

### Slint
- Pro: Has an official Figma export plugin
- Con: GPL license constraint, wgpu integration less clean than iced
- Why not: License and weaker wgpu story

### Floem, Vizia, Xilem/Masonry, Relm4/gtk4-rs, Kas, Ribir, Cushy, OrbTk, Azul, Druid
- All rejected for various combinations of: too immature, too niche, discontinued, poor Windows support, or poor wgpu integration

## Implement State synchronization in Tauri

### Type generation: tauri-specta
`#[derive(specta::Type)]` on Rust structs auto-generates TypeScript types and typed command wrappers. Zero manual type duplication.

### Reactive sync: Synced<T> + JSON Patch

Rust wrapper (~60 lines) auto-computes and emits RFC 6902 JSON patches on mutation:

```rust
pub struct Synced<T: Serialize + Clone> {
    value: T,
    event_name: &'static str,
    app_handle: AppHandle,
}

impl<T: Serialize + Clone> Synced<T> {
    pub fn mutate(&mut self, f: impl FnOnce(&mut T)) {
        let old = serde_json::to_value(&self.value).unwrap();
        f(&mut self.value);
        let new = serde_json::to_value(&self.value).unwrap();
        let patch = json_patch::diff(&old, &new);
        if !patch.0.is_empty() {
            self.app_handle.emit(self.event_name, &patch).ok();
        }
    }
}
```

TypeScript helper (~15 lines) creates a Svelte store that auto-syncs:

```ts
function createSyncedStore<T>(eventName: string, commandName: string): Readable<T> {
    const store = writable<T | null>(null);
    invoke<T>(commandName).then(v => store.set(v));
    listen(eventName, e => { store.update(s => { applyPatch(s, e.payload); return s; }); });
    return store;
}
```

**REJECTED:** I don't want the complexity of syncing backend and frontend, even if I can setup tooling to help simplify, it's the kind of thing that you forget from time to time, and that causes trouble to new devs

## Debuggability analysis

### CPU debugging (VS Code breakpoints)

| Framework | Ease | Notes |
|---|---|---|
| **Tauri** | Good | Separate processes (Rust backend + webview frontend). Rust breakpoints work via CodeLLDB. Frontend debugged via DevTools. IPC boundary can make tracing data flow harder. |
| **Dioxus Desktop** | Good | Same as Tauri (uses wry/tao). Dioxus 0.7 adds press 'd' to attach LLDB. |
| **Dioxus Native (Blitz)** | Good | Single process, all Rust. Breakpoints work everywhere. Simplest debugging story. |
| **iced** | Standard | Single process, all Rust. Async event loop can make breakpoints in async functions unreliable. |
| **Slint** | Standard | Single process. Some users report difficulty with breakpoints. |

**Tauri's trade-off**: The process boundary means you can't step from a TypeScript event handler into the Rust command that handles it. But browser DevTools for the frontend + CodeLLDB for the backend is a well-understood workflow.

### GPU debugging (RenderDoc)

| Framework | RenderDoc support | Notes |
|---|---|---|
| **Tauri** | Custom rendering only | Webview rendering is invisible to RenderDoc. Our custom wgpu rendering (Runtime) IS capturable - it runs in the Rust process, not the webview. Launch the Tauri app from RenderDoc and capture frames of the wgpu work. |
| **Dioxus Desktop** | Same as Tauri | Webview = invisible. Custom wgpu = capturable. |
| **Dioxus Native (Blitz)** | Full | All rendering goes through wgpu (via Vello). Both UI and custom rendering visible in RenderDoc. |
| **iced** | Full | All rendering through wgpu. Most mature GPU debugging story. |
| **Slint** | Depends on backend | FemtoVG+wgpu or Skia: yes. |

**Key insight for Tauri**: The part we actually need to debug with RenderDoc - our shader pipeline (compiler output, render passes, textures) - runs as wgpu calls in the Rust process, which RenderDoc captures just fine. We don't need to debug the webview's rendering.

### Frontend/layout debugging

| Framework | Tool | Quality |
|---|---|---|
| **Tauri** | Browser DevTools | Excellent. Full CSS inspector, DOM tree, network tab, JS profiler. |
| **Dioxus Desktop** | Browser DevTools | Same as Tauri. |
| **Dioxus Native (Blitz)** | None (Alt+D shows layout overlay) | Poor. No CSS inspector, no DOM tree. |
| **iced** | None | No layout debugging tools. |
| **Slint** | Slint Live Preview + debug console | Moderate. Preview tool shows layout, 1.12 adds debug console. |

**This is a major Tauri advantage.** Being able to right-click -> Inspect Element, tweak CSS live, and see the box model is invaluable for UI development. No native framework matches this.

## Key findings

### Blitz current state (March 2026)
- Alpha, integrated into Dioxus 0.7 as "Dioxus Native"
- Renders via Vello (GPU compute shaders) on wgpu, ~120fps
- PR #3979 adds wgpu canvas integration (zero-copy texture embedding)
- CSS Flexbox + Grid work, absolute positioning works
- Uses Stylo (Firefox's CSS engine) + Taffy (layout) + AccessKit (accessibility)
- Gaps: 2D transform hit detection broken, `mouseover` missing, form events incomplete

### Web performance for node graphs
- Not a bottleneck. DOM + Canvas hybrid handles 1000 nodes fine
- Figma uses WebGL/WebGPU because they render an infinite vector canvas at 120fps - fundamentally different problem
- Web app slowness comes from network latency (not applicable to local webview) and JS bundle overhead

### Blitz vs browser for node graphs
- Everything GPU-rendered via Vello - 1000 rectangles with text is trivial
- No separate canvas concept needed - wgpu canvas integration embeds GPU content directly in layout tree
- Infinite canvas caveat: CSS 2D transforms have broken hit detection. Workaround: manually offset node positions instead of using CSS transform

### RSX is HTML/CSS
- Dioxus RSX is just HTML elements with CSS classes in Rust syntax: `div { class: "flex gap-2 p-4" }`
- For Lua plugin UI: Blitz can parse raw HTML/CSS strings, so plugins generate HTML that Blitz renders natively

### Custom widgets
- Pattern: CSS layout for structure + wgpu canvas for GPU rendering + Dioxus event handlers for interaction
- Basic mouse events (mousedown/mousemove/mouseup) work in Blitz - sufficient for ImGui-style drag widgets

### Backend mixing
- Cannot mix webview and Blitz in the same window. Pick one backend per build.
