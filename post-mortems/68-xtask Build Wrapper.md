# xtask Build Wrapper

*2026 May 7*

## Context

`ffmpeg-sys-the-third` needs `FFMPEG_DIR` set on Windows (to find the bundled prebuilt FFmpeg) but **unset** on Linux/macOS (so it falls through to `pkg-config` against system FFmpeg). Cargo's `[env]` in `.cargo/config.toml` is global, so we can't put `FFMPEG_DIR` there and have it apply only on one target. Instead, [src/xtask](../src/xtask) is a small workspace member that sets the env conditionally and forwards to cargo. Contributors run `cargo xtask <subcommand>` instead of `cargo <subcommand>`.

## Research: cargo cannot set env per target

Verified empirically on cargo 1.93 (stable, Dec 2025) and the matching nightly. The intuitive syntax silently does nothing:

```toml
[target.'cfg(windows)'.env]
FFMPEG_DIR = "..."
```

Cargo emits `warning: unused key 'env' in [target] config table 'cfg(windows)'` and the build script sees `FFMPEG_DIR` as unset. No documented or `-Z` unstable feature enables it. Tracking issue: [cargo#12625](https://github.com/rust-lang/cargo/issues/12625), open since 2023 with no landed implementation.

Build scripts also cannot inject env into upstream build scripts: `cargo:rustc-env` only affects the same crate's rustc invocation, and the `links = "..."` / `DEP_*` propagation flows from a crate to its dependents, not the other way. So `ffmpeg-prebuilt`'s build script cannot set `FFMPEG_DIR` for `ffmpeg-sys-the-third` (which is upstream of it in the dep graph).

Conclusion: there is no cargo-native way to make `cargo build` work directly on all platforms with a single config. Some out-of-tree mechanism is required.

## Decision: xtask wrapper crate

Alternatives considered:

- **`justfile` + `cargo install just`** - clean syntactically, but adds a per-contributor install. Real friction.
- **`build.sh` + `build.ps1`** - no install but two scripts to maintain, and Windows users on PowerShell vs Git Bash hit different paths.
- **`direnv` + `.envrc`** - auto-loads env when you `cd` in, requires per-contributor install (heavier than `just`).
- **Bundle prebuilt FFmpeg for *all* platforms** in `ffmpeg-prebuilt` so one `FFMPEG_DIR` works everywhere. Rejected: BtbN doesn't ship macOS prebuilts, so we'd have to source them ourselves (build on a Mac, or extract from Homebrew bottles) and refresh them every FFmpeg version bump. Repo grows ~50 MB per macOS arch. Also on Linux it's akward and we would rather install via the package manager.
- **Fork `ffmpeg-sys-the-third`** to read a different env var or fall back differently. Heavy ongoing maintenance burden for a Windows-specific paper cut.
- **Document manual `FFMPEG_DIR=...` in shell** - works but bad DX; every contributor has to know the magic env name, and CI configs replicate the value.

`xtask` wins on: zero external installs (it's a workspace member, compiled by cargo on first run), per-target detection (parses `--target` from forwarded args, falls back to host OS via `cfg!`), and pure Rust (matches the rest of the workspace). ~~The cost is one new word in the build command (`cargo xtask build` instead of `cargo build`), accepted as the smallest available friction.~~ Superseded by `75-xtask Demoted to CI Only.md`: plain `cargo` is now the documented default for local dev after a one-time `FFMPEG_DIR` setup on Windows; xtask is kept only for CI where the per-runner setup isn't worth automating.

## Trade-offs accepted

- **rust-analyzer / IDE bypasses xtask.** The IDE runs `cargo check` directly, so on Windows it won't have `FFMPEG_DIR` set and `ffmpeg-sys-the-third`'s build script fails the header check. Contributors on Windows must set `FFMPEG_DIR` in their shell profile or in `rust-analyzer.cargo.extraEnv`.
- **Linux->macOS cross-compile is user-managed.** xtask only knows about the Windows prebuilt; for `--target=*-apple-darwin` it leaves `FFMPEG_DIR` unset, which means the linker has nothing to link macOS dylibs against. The contributor must set `FFMPEG_DIR` themselves to a macOS prebuilt they've sourced (Homebrew bottle, third-party build, or one built on a Mac), plus install `cargo-zigbuild` or `osxcross`. Bundling macOS prebuilts in `ffmpeg-prebuilt` was deferred because cross-compile isn't routine yet.
- **Friendly first-failure when the setup is missing.** [`ffmpeg-prebuilt/build.rs`](../src/packages/ffmpeg-prebuilt/build.rs) panics with a project-specific message when (a) the target is Windows and `FFMPEG_DIR` is unset/empty (someone forgot xtask) or (b) the target is Linux/macOS and either `pkg-config` is missing or `libavformat` isn't findable. On Linux/macOS the message pastes the full multi-package apt/brew command; on Windows it prints the literal `[Environment]::SetEnvironmentVariable` call with the resolved absolute path. This converts the previous cryptic LNK1104 / generic pkg-config-rs "install libavformat-dev or libavformat-devel" hint into a one-paste fix.

## Things learned

- **sccache + many `--cfg` flags hits Windows' 32 KB `CreateProcess` limit.** While debugging the original FFmpeg work, `RUSTC_WRAPPER=sccache` failed with `os error 206: The filename or extension is too long`. The cause: sccache forwards the entire rustc command line through `CreateProcess`, and the (then-current) `ffmpeg-sys-next` emitted ~600 `--cfg avcodec_version_greater_than_X_Y` flags, exceeding 32 KB. Resolved transitively by migrating to `ffmpeg-the-third`, which emits dramatically fewer cfgs. sccache 0.14 still does not use Windows response files. If a future sys-crate emits explosive cfg lists, the same wall will reappear; workaround is `RUSTC_WRAPPER= cargo build` for the affected crate.
- **Empty-string != unset for env vars cargo passes through.** ffmpeg-sys-the-third checks `env::var("FFMPEG_DIR")` which returns `Ok("")` for an empty-but-set variable, and the build script then tries to use that empty path and errors. To "unset" cleanly from a wrapper, use `Command::env_remove`, not `Command::env(name, "")`.
