# Build Tooling / CI - Gotchas

On-demand deep-dive for build tooling (cargo wrappers, build scripts, sccache) and CI. Read before touching `xtask`, `build.rs` files, or the GitHub Actions workflows. Part of the guidelines set; `GENERAL.md` holds the always-on rules.

## Gotchas

- **sccache + many `--cfg` flags hits Windows' 32 KB `CreateProcess` limit** - sccache forwards the entire rustc command line through `CreateProcess`, so a sys-crate emitting hundreds of `--cfg` flags fails with `os error 206: The filename or extension is too long` (sccache 0.14 still doesn't use Windows response files). Currently avoided because `ffmpeg-the-third` emits few cfgs; if a future sys-crate emits an explosive cfg list, work around with `RUSTC_WRAPPER= cargo build` for the affected crate. See `68-xtask Build Wrapper.md`
- **Empty-string != unset for env vars cargo passes to build scripts** - `env::var("FFMPEG_DIR")` returns `Ok("")` for an empty-but-set variable, and build scripts then try to use the empty path and error. To "unset" cleanly from a wrapper, use `Command::env_remove`, not `Command::env(name, "")`. See `68-xtask Build Wrapper.md`
- **`cargo build` does not compile `#[cfg(test)]` code** - so a compiler-driven rename (rename the definition, then fix every site the compiler reports) silently misses call sites inside test modules, and they only surface later at `cargo test`. Use `cargo build --all-targets` or `cargo test --no-run` whenever the compiler is the thing finding your call sites. Same trap for a clean-build check: `--all-targets` is what proves test code still compiles.
