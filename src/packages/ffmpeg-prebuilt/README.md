# ffmpeg-prebuilt

The FFmpeg Coollab decodes videos and audio files with: a minimal LGPL build of FFmpeg, with dav1d for AV1, made by [`build-ffmpeg.yml`](../../../.github/workflows/build-ffmpeg.yml) for Windows x64, Linux x64 and macOS (universal), and published as a release of this repository. `release.json` pins that release and each platform's checksum; nothing else of it is in git.

`python src/packages/ffmpeg-prebuilt/update.py` fetches the pinned release's archive for the machine it runs on, and unpacks it here:

- `include/` - the headers.
- `lib/` - the libraries: the DLLs and import libraries on Windows, on Linux and macOS each library under the name the loader asks for (its SONAME, `libavcodec.so.63`, or its install name, a universal `libavcodec.63.dylib`), with a symlink to it under the name the linker looks for, as FFmpeg installs them. A copy of `release.json` says which release they are.
- `licenses/` and `SOURCE.txt` - the licenses, and the versions and configure line, which the release ships.

`src/.cargo/config.toml` sets `FFMPEG_DIR` to this folder, so `ffmpeg-sys-the-third` links it, with nothing installed. The crate's `build.rs` refuses to build when the `release.json` fetched differs from the pinned one, and copies the libraries into `target/<profile>/`, without the symlinks; the release workflow packages them from there. A package whose binaries decode media calls `ffmpeg_prebuilt::link_beside_the_executable` from its own build script, for the rpath they find the libraries by. CI fetches it in `.github/actions/setup-rust`, cached until `release.json` changes.

Sizes of `lib/` for FFmpeg n9.0.3 and dav1d 1.5.5: Windows 15.6 MB, Linux 11.1 MB, macOS 20 MB.

## Upgrading

1. Change `FFMPEG_TAG`, `DAV1D_TAG` and `RELEASE_TAG` in `build-ffmpeg.yml`, and push it to `main`: it builds and publishes the release. Any other change to what it builds needs a new `RELEASE_TAG` too: the workflow refuses to replace an asset a release already has. A library added to `build-ffmpeg.sh` goes into the `FFMPEG_LIBRARIES` of both `build-ffmpeg.yml` and `release-build.yml`: each copies only the ones it lists, so a library missing from the second builds and runs from `target/` but is left out of the packages.
2. `python src/packages/ffmpeg-prebuilt/update.py --pin <RELEASE_TAG>`, which writes `release.json` and fetches it; commit `release.json`.
3. When the FFmpeg major version changed, bump `ffmpeg-the-third` in `src/Cargo.toml` to a release whose `+ffmpeg-X.Y` matches.
