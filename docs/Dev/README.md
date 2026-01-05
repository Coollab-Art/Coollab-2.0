## Adding a new Variable type

- In `src/Variables/Widgets` add a new Svelte component
- Use that component in `src/Variables/AnyVariable`
- TODO: add to Rust

##

Only create a new package for:
- compiler
- runtime
- UI (main tauri app)
- anything that needs to be shared between several of the packages above