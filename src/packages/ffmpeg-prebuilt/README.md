# ffmpeg-prebuilt

Bundles a Windows FFmpeg distribution (DLLs, MSVC import libraries, headers) sourced from [BtbN's LGPL-shared releases](https://github.com/BtbN/FFmpeg-Builds/releases), plus a `build.rs` that copies the DLLs into `target/<profile>/` for any binary that depends on this crate. Only `runtime`'s opt-in `video` feature pulls it in, which is also why it sits in the workspace's `exclude` rather than its members.

Windows-only. On Linux/macOS, `ffmpeg-sys-the-third` finds FFmpeg via `pkg-config` instead - see [`66-Video Playback Node.md`](../../../post-mortems/66-Video%20Playback%20Node.md) for the rationale.

## Upgrading the FFmpeg version

Run `update.py` with the target FFmpeg major.minor version:

```bash
python src/packages/ffmpeg-prebuilt/update.py 8.1
```

When bumping the FFmpeg major version, also bump `ffmpeg-the-third`'s version in `src/Cargo.toml` to a release whose `+ffmpeg-X.Y` build metadata matches.
