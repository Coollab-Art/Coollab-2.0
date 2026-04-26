# Video Playback Node

*2026-04-08*

## Goal

Add a Runtime node that plays back video files, decoding frames sequentially with looping.

## Library Choice

**Chosen: `ffmpeg-next`** (Rust bindings to FFmpeg)

Alternatives considered:
- **`video-rs`** — simpler API wrapping ffmpeg-next, but adds an `ndarray` dependency we don't need (we just want raw pixel bytes for GPU upload)
- **`gstreamer-rs`** — pipeline-based, too heavyweight for "decode frames sequentially"
- **`ac-ffmpeg`** — less maintained than `ffmpeg-next`

## FFmpeg Distribution

**Chosen: pre-built shared DLLs committed to `lib/ffmpeg/`**

- Downloaded from BtbN GitHub releases (LGPL shared build)
- `FFMPEG_DIR` set via `src/.cargo/config.toml`
- Build script in `src/apps/editor/build.rs` copies DLLs to `target/debug/` automatically

Alternatives considered:
- **Build from source** (`ffmpeg-sys-next` `build` feature) — self-contained but slow first build (~10-20 min), heavy build artifacts
- **Require system install** — fast builds but extra setup per dev machine
- **vcpkg** — middle ground but adds vcpkg dependency

Dynamic linking is used (shared DLLs) because FFmpeg is LGPL.

## Architecture

### Time synchronization

Each video player has its own dedicated Time variable on the blackboard (created by the editor in `create_video_node()`). The variable ID uses `stable_hash_two_strings(video_path, "TIME")` for deterministic IDs across sessions.

This means:
- Video pauses when time pauses (version doesn't change, node is skipped)
- Each video has independent time control
- The existing `update_time()` mechanism advances all Time variables automatically

Alternative considered: reuse the ISF's Time variable. Rejected because the video node lives outside any ISF context — it's a standalone scene type.

### Letterboxing approach

**Chosen: shader UV math, not texture resizing**

When an image/video texture has a different aspect ratio than the render pass, the ISF sampling functions (`_coollab_img_norm_pixel_{name}`, `_coollab_img_pixel_{name}`) compute letterbox UVs using `{name}CoollabSize` and `RENDERSIZE`, returning `vec4(0.0)` outside bounds. No resize node, no CPU work.

For standalone video scenes (no ISF shader), the render loop blit applies letterboxing via `letterbox_rect`.

Alternatives considered:
- **`ResizeToRenderSize` node** — adds a full resize pass per frame per image, very expensive for 1080p video. The CPU resize path was especially slow. Rejected.
- **`ClampToBorder` address mode** — would need `ADDRESS_MODE_CLAMP_TO_BORDER` feature flag, not universally supported. Also doesn't handle the UV remapping itself.

### TextureBlitter default filter

Changed from `Nearest` to `Linear`. All three sampler filters (`mag_filter`, `min_filter`, `mipmap_filter`) now match the configured `sample_type`. Previously only `mag_filter` was set, causing jagged downscaling.

### ffmpeg-next EAGAIN handling

`ffmpeg_next::Error::Other { errno }` stores the **positive** POSIX error code (the Rust wrapper calls `AVUNERROR` internally). Match against `ffmpeg_next::ffi::EAGAIN` (positive), NOT `AVERROR(EAGAIN)` (negative).

## Future Work

- Seeking support (currently only sequential decoding with seek-to-start for looping)
- Hot reload on file change
- Audio track extraction
- Hardware-accelerated decoding
