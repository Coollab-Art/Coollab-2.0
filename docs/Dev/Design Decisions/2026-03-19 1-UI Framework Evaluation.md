# UI Framework Evaluation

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
- Con: Same fundamental layout limitations as DearImGui - lateral move
- Why not: We left ImGui specifically because of layout limitations

### Slint
- Pro: Has an official Figma export plugin
- Con: GPL license constraint, wgpu integration less clean than iced
- Why not: License and weaker wgpu story

### Floem, Vizia, Xilem/Masonry, Relm4/gtk4-rs, Kas, Ribir, Cushy, OrbTk, Azul, Druid
- All rejected for various combinations of: too immature, too niche, discontinued, poor Windows support, or poor wgpu integration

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

## Notes for later

- Monitor Blitz CSS support matrix at https://blitz.is/status/css
- When 2D transform hit detection is fixed in Blitz, switch infinite canvas from manual offsets to CSS transform
- Investigate Blitz's form event completeness before building complex variable editors
- The full evaluation with tier rankings is saved in the plan file
