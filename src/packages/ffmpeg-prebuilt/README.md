# ffmpeg-prebuilt

The FFmpeg Coollab decodes videos with: a minimal LGPL build of FFmpeg, with dav1d for AV1, made by [`build-ffmpeg.yml`](../../../.github/workflows/build-ffmpeg.yml) for Windows x64, Linux x64 and macOS (universal). `SOURCE.txt` names the versions and the configure line, `licenses/` holds their licenses.

- `include/` - the headers, the same on every platform.
- `lib/` - every platform's libraries side by side, their names never colliding: the DLLs and import libraries for Windows, the `.so.N` under its SONAME (and a linker script as `.so`) for Linux, one universal `.dylib` per library for macOS.

`src/.cargo/config.toml` sets `FFMPEG_DIR` to this folder, so `ffmpeg-sys-the-third` links it on every platform, with nothing installed. The crate's `build.rs` copies the target's libraries into `target/<profile>/`, under the names the loader asks for; the release workflow packages them from there.

Sizes of `lib/` for FFmpeg n9.0.3 and dav1d 1.5.5: Windows 13.7 MB, Linux 9.9 MB, macOS 18 MB.

## Upgrading

1. Change `FFMPEG_TAG`, `DAV1D_TAG` and `RELEASE_TAG` in `build-ffmpeg.yml`, and push it to `main`: it builds and publishes the release.
2. `python src/packages/ffmpeg-prebuilt/update.py <RELEASE_TAG>`.
3. When the FFmpeg major version changed, bump `ffmpeg-the-third` in `src/Cargo.toml` to a release whose `+ffmpeg-X.Y` matches.
