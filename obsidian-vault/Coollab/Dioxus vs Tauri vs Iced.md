## Dioxus
- ✅ Easier to integrate many wgpu textures (color ramp, scene preview). But how dooes it work if the texture is rendered by the backend? Do we need to render in the frontend as wasm in the page? -> No, Rust runs natively (with both webview and Blitz). With blitz the UI renderer will be in the same (native) process and have access to our wgpu textures
- ✅ Can export to web by default (editor in the web! very good for beta-testing, and for users to test the app before installing)
- ❌ No auto-updates?
~~- ❌ No separate back and front processes (the backend could cause the UI to lag?)~~ -> Wrong! With webview it's two separate processes, but with blitz it's not
- ✅ Simpler / more performant to communicate between back and front ?
- ❌ No nice web ecosystem of component libraries etc (svelte-flow to draw node graphs!!) I will have to reimplement a nodes library myself
- ❌ Slightly higher barrier to entry to write UI, not just regular web
- ❌ Blitz is really not ready yet (laggy, no full html / css features supported). But we could use the default desktop renderer for now, and know that it will be easy to switch to Blitz in the future to support seamless wgpu texture display in the frontend
- ✅ Shared types between back and front, no need to duplicate the codebase and keep them in sync all the time
- ✅ Rust hot-reloading
- ✅ Proper HTTP API? Makes it easier for plugins to interact with the backend, as opposed to Tauri commands/events?
- ✅ Very easy port of the editor to the web (but Tauri is probably very easy too, need to investigate)
- ✅ Better perf with Blitz than webview?

## Tauri
- ✅ Forcing us to decouple back and front is good, we get CTRL+Z (commands), copy-paste (because we already send a json describing the group of nodes to the UI, with only the relevant data)
- ✅ Reuse the Svelte ecosystem
- ✅ Easier to integrate web developpers
- ✅ A good decoupling of back and front makes it easier to change JS framework afterwards (though we want to avoid changing framework anyways)

## Iced
- ✅ Very nice and easy to use
- ✅ wgpu texture integration
- ❌ More complex Figma->Code workflow, might not have all the styling options available
- ❌ Nodes / Plugins can't declare their custom UI easily
- ❌ No hot-reloading
- ❌ No lazy loading of images in nodes menu
- ❌ Hard to use the normal widgets inside the node graph