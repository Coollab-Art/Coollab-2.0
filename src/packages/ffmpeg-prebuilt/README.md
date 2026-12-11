# ffmpeg-prebuilt

The FFmpeg Coollab decodes videos with: a minimal LGPL build of FFmpeg, with dav1d for AV1, made by [`build-ffmpeg.yml`](../../../.github/workflows/build-ffmpeg.yml) for Windows x64, Linux x64 and macOS (universal), and published as a release of this repository. `release.json` pins that release and each platform's checksum; nothing else of it is in git.

`python src/packages/ffmpeg-prebuilt/update.py` fetches the pinned release's archive for the machine it runs on, and unpacks it here:

- `include/` - the headers.
- `lib/` - the libraries: the DLLs and import libraries on Windows, the `.so.N` under its SONAME (and a linker script as `.so`) on Linux, one universal `.dylib` per library on macOS. `FETCHED_RELEASE.txt` says which release they are.
- `licenses/` and `SOURCE.txt` - the licenses, and the versions and configure line, which the release ships.

`src/.cargo/config.toml` sets `FFMPEG_DIR` to this folder, so `ffmpeg-sys-the-third` links it, with nothing installed. The crate's `build.rs` refuses to build when the release fetched is not the one pinned, and copies the libraries into `target/<profile>/`, under the names the loader asks for; the release workflow packages them from there. CI fetches it in `.github/actions/setup-rust`.

Sizes of `lib/` for FFmpeg n9.0.3 and dav1d 1.5.5: Windows 13.7 MB, Linux 9.9 MB, macOS 18 MB.

## Upgrading

1. Change `FFMPEG_TAG`, `DAV1D_TAG` and `RELEASE_TAG` in `build-ffmpeg.yml`, and push it to `main`: it builds and publishes the release.
2. `python src/packages/ffmpeg-prebuilt/update.py --pin <RELEASE_TAG>`, which writes `release.json` and fetches it; commit `release.json`.
3. When the FFmpeg major version changed, bump `ffmpeg-the-third` in `src/Cargo.toml` to a release whose `+ffmpeg-X.Y` matches.
