## File organization

The various apps are in `src-apps`:
- the `editor` is the main Coollab app
- the `player` is a runtime that renders project files, fully optimized, can be compiled to run in a webpage
- the `launcher` allows users to select their version and manage their projects
- the `playground` is a setup for dev to easily test things without having to compile the main application. You shouldn't commit your changes made to the playground, just use it locally to test things

Whenever code needs to be shared between some apps, we put that code in a package in `src-packages`

All apps and packages must be declared as workspace members in the root cargo.toml

## Getting started

All cargo commands run from `src/`:

```bash
cd src
```

Use `cargo xtask <subcommand>` instead of plain `cargo <subcommand>` for any build/run/test. The wrapper (at [`src/xtask/`](../../src/xtask/)) sets `FFMPEG_DIR` for Windows targets (pointing at the bundled prebuilt FFmpeg) and unsets it for Linux/macOS targets so `ffmpeg-sys-the-third` falls through to `pkg-config`. Cargo doesn't support target-conditional `[env]`, hence the wrapper.

On Linux/macOS, install FFmpeg + `pkg-config` via your package manager first (`ffmpeg-sys-the-third` calls `pkg-config` to discover the system FFmpeg headers and libs):

```bash
# Debian/Ubuntu
sudo apt install pkg-config libavformat-dev libavcodec-dev libavfilter-dev libavdevice-dev libavutil-dev libswresample-dev libswscale-dev

# macOS
brew install ffmpeg pkg-config
```

Build and run an app:

```bash
cargo xtask run -p editor
```

Run the snapshot test suite:

```bash
cargo xtask run -p tests
```

Filter to a single test file or folder:

```bash
cargo xtask run -p tests -- --file Name
cargo xtask run -p tests -- --folder dir
```

## IDE setup

To get tailwind completion in rsx macros: Install tailwind vscode extension, and in settings.json add
```json
"tailwindCSS.experimental.classRegex": ["class: \"(.*)\""],
"tailwindCSS.includeLanguages": {
    "rust": "html",  
},
```

## Adding a new Variable type

- In `src-variables/src` create a new var_xxx file
- In `src/Variables/Widgets` add a new Svelte component
- Use that component in `src/Variables/AnyVariable`

##

Only create a new package for:
- compiler
- runtime
- UI (main tauri app)
- anything that needs to be shared between several of the packages above

## Error Messages

- Don't just say what is wrong, propose solutions ("Try to reboot your computer", etc.)

#### Build great debug tools

They will help you a lot later down the road. And they can also be helpful to users, so keep them in the final build: for example to view the history, or the registries.

## Adding shadcn components

https://www.shadcn-svelte.com/docs/components