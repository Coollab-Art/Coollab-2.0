The model importer behind [[3D Renderer]] - the `asset-importer` crate wrapping assimp, used by `compiler-frontend`'s `renderer_3d/model_parsing.rs`.

### How do we source the assimp binary?

Purely a build-speed vs reproducibility tradeoff, undecided. Currently `build-assimp`, i.e. compiled from source via cmake - the workspace previously pinned the `system` feature, which needs a system assimp through pkg-config/vcpkg and hard-fails without vcpkg installed.

- The cost of the status quo: the cmake build of assimp is a chunk of every iteration, and it dragged the full models suite to 19 minutes.
- The crate's `prebuilt` feature downloads a `.tar.gz` from the crate author's GitHub releases at build time. Fast and zero setup, but **no checksum verification at all** (nothing in `prebuilt.rs` hashes what it downloads), it needs network access in CI, and it breaks outright if the author hasn't published an archive for a target we build for. => leaning NO on the network path for CI, for the same supply-chain reason we vendor ffmpeg.
- Vendor a prebuilt assimp into the repo the way `src/packages/ffmpeg-prebuilt` already does (194MB, 164 files, with an `update.py`), and point `ASSET_IMPORTER_PACKAGE_DIR` at it. Reproducible *and* fast, at the cost of repo size. Follows a precedent that already exists here.

Whichever we pick decides whether the 13 Draco-compressed glTF test models can ever load: Draco is a cmake option on assimp, so it depends on how the binary was built. Note also that `build-assimp` is why `[profile.dev.package."*"] debug = false` is load-bearing - see `guidelines/build-ci.md`.
