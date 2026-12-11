# Video Playback Node

*2026 April 8*

*How the player decodes (on the UI thread, sequentially from its cursor) is superseded by [348-Video Decoding as Jobs.md](348-Video%20Decoding%20as%20Jobs.md); the library choice below still holds, and the distribution was rewritten on 2026 December 11 (below).*

## Goal

Add a Runtime node that plays back video files, decoding frames sequentially with looping.

## Library Choice

**Chosen: `ffmpeg-the-third`** (Rust bindings to FFmpeg, imported as `ffmpeg` via a Cargo rename)

Originally picked `ffmpeg-next`. Migrated to `ffmpeg-the-third` (the actively maintained community fork) once `ffmpeg-next` was effectively unmaintained. The migration also coincided with bumping the prebuilt FFmpeg from 7.1 to 8.1, since `ffmpeg-the-third 5.x` targets the 8.1 ABI. Later bumped to `ffmpeg-the-third` 6 and FFmpeg 9.0.

Alternatives considered:
- **`video-rs`** - simpler API wrapping the same bindings, but adds an `ndarray` dependency we don't need (we just want raw pixel bytes for GPU upload)
- **`gstreamer-rs`** - pipeline-based, too heavyweight for "decode frames sequentially"
- **`ac-ffmpeg`** - less maintained

## FFmpeg Distribution

**Chosen: pre-built shared distribution committed to the `ffmpeg-prebuilt` crate (`src/packages/ffmpeg-prebuilt/`)**

~~The crate ships the LGPL-shared distribution from BtbN GitHub releases. We keep only what each piece of the toolchain actually reads:

- `bin/*.dll` - loaded at runtime; copied into `target/<profile>/` by the crate's `build.rs`. Auto-discovered via `bin/*.dll` glob, so version bumps don't need code edits.
- `lib/*.lib` - MSVC import libraries; the linker resolves `extern "C"` symbols against these.
- `include/` - headers; `ffmpeg-sys-the-third`'s build script does a header check.
- `LICENSE.txt` - LGPL compliance.

We deliberately drop everything else BtbN ships: `bin/ffmpeg.exe`/`ffplay.exe`/`ffprobe.exe` (we don't run them), `lib/*.def` (only used to regenerate `.lib` for other toolchains), `lib/lib*.dll.a` (mingw/gcc import libraries; we use MSVC), `lib/pkgconfig/` (only consulted when `FFMPEG_DIR` is unset). [`update.py`](src/packages/ffmpeg-prebuilt/update.py) filters everything down to just the four kept pieces.

`runtime` depends on `ffmpeg-prebuilt`, so the DLL copy happens automatically for any binary transitively depending on `runtime` (editor-dioxus, tests, etc.) - no per-binary build script needed.

The bundled distribution is **Windows-only**. On Linux/macOS, `ffmpeg-sys-the-third` falls through to `pkg-config` (system FFmpeg). Cargo's `[env]` in `.cargo/config.toml` is global, so we can't set `FFMPEG_DIR` only on Windows from cargo config alone. Instead, [src/xtask](src/xtask) is a thin wrapper: `cargo xtask build` sets `FFMPEG_DIR` for Windows targets and unsets it elsewhere, then forwards to cargo. For Linux->macOS cross-compile, the user sets `FFMPEG_DIR` themselves to point at a macOS prebuilt they've sourced - bundling macOS dylibs is deferred until cross-compile becomes routine.~~

Alternatives considered:
- **Build from source** (`ffmpeg-sys-the-third` `build` feature) - self-contained but slow first build (~10-20 min), heavy build artifacts
- **Require system install** - fast builds but extra setup per dev machine
- **vcpkg** - middle ground but adds vcpkg dependency

Dynamic linking is used (shared DLLs) because FFmpeg is LGPL.

### Our own FFmpeg, on every platform (2026 December 11)

The video player came back on by default in every build, so FFmpeg had to ship on Linux and macOS too, and work with plain `cargo` everywhere. `ffmpeg-prebuilt` now holds an FFmpeg we build ourselves: `build-ffmpeg.yml`, run only when its pinned versions change, builds FFmpeg n9.0.3 with dav1d 1.5.5 for Windows x64, Linux x64 (on ubuntu-22.04, the release runner, for its glibc) and macOS (universal, through `lipo`, deployment target 11.0, `@rpath` install names), and publishes them as the assets of a release `update.py` fetches. The configure line is minimal LGPL: `--disable-gpl --disable-everything`, then only the decoders, demuxers and parsers of the files `VIDEO_FILE_EXTENSIONS` lists, the `file` protocol, and avutil, avcodec, avformat and swscale (`ffmpeg-the-third` limited to `codec`, `format` and `software-scaling`). ~~The three platforms' library files never collide by name, so they sit side by side in one `lib/`, and~~ `update.py` fetches the machine's own platform into the gitignored `include/`, `lib/` and `licenses/`, pinned with its checksums by `release.json`, and one `FFMPEG_DIR` in `src/.cargo/config.toml` serves every platform: `xtask` is gone (`68-xtask Build Wrapper.md`). Its `lib/` measured 13.7 MB on Windows, 9.9 MB on Linux and 18 MB on macOS, 42 MB in all against BtbN's 150 MB of Windows DLLs.

- **Fetched for the building machine, vs every platform's libraries committed.** Committed, every clone carries the two platforms it never builds for, and every bump adds 42 MB to the history for good. Fetched, a dev runs `update.py` once, and again after a pull that moves `release.json`: `ffmpeg-prebuilt`'s build script fails with that command when the fetched release is not the pinned one. The fetch can't run inside cargo, since `ffmpeg-sys-the-third`'s build script, which reads `FFMPEG_DIR`, may run before `ffmpeg-prebuilt`'s; CI runs it in the `setup-rust` action. The user's reason: "This would avoid a dev on windows having to install the linux and mac ones".

- **BtbN's builds, vs our own.** BtbN ships no macOS build, and its LGPL build is every codec, filter and device: 150 MB of DLLs committed to git at every bump. The user chose our own build, with the same codec set on every platform, so the tests' clips test what every user gets.
- **A system FFmpeg through pkg-config on Linux and macOS, vs bundled.** A user's FFmpeg is whatever version their distribution or Homebrew has (Ubuntu 22.04's 4.4 is too old for our bindings), so a release would link one version and run on another, and every dev would have to install it. Bundled, plain `cargo` builds video with nothing installed.
- **dav1d for AV1, vs FFmpeg's native AV1 decoder.** FFmpeg's own AV1 decoder only decodes through a hardware accelerator; dav1d is the software one, BSD-licensed, linked statically into avcodec.
- **No hardware decoding (VideoToolbox, D3D11VA, VAAPI) in the build**, as `348-Video Decoding as Jobs.md` records: its frames live on another API's device.

## Architecture

### Time synchronization

~~Each video player has its own dedicated Time variable on the blackboard (created by the editor in `create_video_node()`). The variable ID uses `stable_hash_two_strings(video_path, "TIME")` for deterministic IDs across sessions.~~

~~This means:~~
~~- Video pauses when time pauses (version doesn't change, node is skipped)~~
~~- Each video has independent time control~~
~~- The existing `update_time()` mechanism advances all Time variables automatically~~

~~Alternative considered: reuse the ISF's Time variable. Rejected because the video node lives outside any ISF context - it's a standalone scene type.~~

The blackboard is gone. A video file is a scene (`video-file` crate) whose time input inherits the clock's current time (`ClockRole::CurrentTime`), as any scene's does: unwired, it plays with the preview's time; wired, it plays at whatever time the user gives it (a speed, an offset).

### Letterboxing approach

~~**Chosen: shader UV math, not texture resizing**~~

~~When an image/video texture has a different aspect ratio than the render pass, the ISF sampling functions (`_coollab_img_norm_pixel_{name}`, `_coollab_img_pixel_{name}`) compute letterbox UVs using `{name}CoollabSize` and `RENDERSIZE`, returning `vec4(0.0)` outside bounds. No resize node, no CPU work.~~

~~For standalone video scenes (no ISF shader), the render loop blit applies letterboxing via `letterbox_rect`.~~

Update: the in-shader letterboxing for IMPORTED images was reverted to default 1:1 UV sampling. See `73-IMPORTED Image Sampling.md`. ~~The `add_texture_2d_letterboxed` helper is kept in `compile_isf.rs` under `#[allow(dead_code)]` for a future opt-in but has no caller today.~~ Neither `letterbox_rect` nor `add_texture_2d_letterboxed` exists any more: a video's frame spans its scene like an image file's (`HirSetImageSpan`), and the root's fit to the render size places it (`253-Root Fitted to the Render Size.md`).

Alternatives considered:
- **`ResizeToRenderSize` node** - adds a full resize pass per frame per image, very expensive for 1080p video. The CPU resize path was especially slow. Rejected.
- **`ClampToBorder` address mode** - would need `ADDRESS_MODE_CLAMP_TO_BORDER` feature flag, not universally supported. Also doesn't handle the UV remapping itself.

### TextureBlitter default filter

Changed from `Nearest` to `Linear`. All three sampler filters (`mag_filter`, `min_filter`, `mipmap_filter`) now match the configured `sample_type`. Previously only `mag_filter` was set, causing jagged downscaling.

### ffmpeg EAGAIN handling

`ffmpeg::Error::Other { errno }` stores the **positive** POSIX error code (the Rust wrapper calls `AVUNERROR` internally). Match against `ffmpeg::ffi::EAGAIN` (positive), NOT `AVERROR(EAGAIN)` (negative).
