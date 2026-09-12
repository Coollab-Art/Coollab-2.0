# xtask Demoted to CI Only

*2026 May 21*

Per `68-xtask Build Wrapper.md`, all local build commands ran through `cargo xtask` so `FFMPEG_DIR` got set correctly on Windows and unset on Linux/macOS. We flipped: plain `cargo build` / `cargo run` / `cargo run -p tests` are now the documented default for local dev. ~~`cargo xtask` is mentioned only in the context of CI.~~

*Partially superseded by `169-Effect Previews.md`: xtask now also hosts the repo's own **tasks** (`cargo xtask preview`), which are documented for local dev. What this post-mortem settled still stands for the part it was about - xtask is not the way to invoke **cargo** locally, so `cargo build` stays the default and no task duplicates a plain cargo command. The two coexist because a task is a thing cargo has no verb for, not a wrapper around one.*

## Why flip

The `ffmpeg-prebuilt` build script already prints a friendly error with two options when `FFMPEG_DIR` is missing on Windows: (1) use xtask, or (2) run a one-time PowerShell `[Environment]::SetEnvironmentVariable('FFMPEG_DIR', <prebuilt-dir>, 'User')` + restart. Option (2) is a 30-second setup, after which plain `cargo` and rust-analyzer both work without thought. Once that's done, `cargo xtask` is pure overhead - an extra word in every command, twice the dev-doc surface, a routinely-stale reference target.

## Alternatives considered

- **Keep xtask as the documented default.** Rejected: forces every dev to type / read / remember `xtask` even after the one-time setup makes it unnecessary.
- **Mention xtask as fallback alongside plain cargo in every example** (`cargo build` (or `cargo xtask build` if you skipped setup)). Rejected: every command becomes a verbose explanation; doesn't actually help the dev who just wants to copy-paste.
- **Document the Windows setup but leave xtask as the default in command examples.** Rejected: half-measure. Either xtask is the default or it isn't.

## Trade-offs accepted

- **Windows devs need a one-time setup step.** Documented in `GETTING_STARTED.md`. If they skip it, `ffmpeg-prebuilt`'s build script tells them the exact PowerShell line on first failure.
- **CI keeps using xtask.** No per-runner setup, works on a fresh machine. The wrapper continues to exist in `src/xtask/` unchanged.
- **`68-xtask Build Wrapper.md`'s framing is partially superseded.** The "smallest available friction" claim no longer reflects current convention - strikethrough applied there with a pointer back here.
