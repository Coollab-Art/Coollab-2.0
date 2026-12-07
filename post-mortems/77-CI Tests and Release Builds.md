# 77-CI Tests and Release Builds

*2026 May 25*

Shipped two GitHub Actions workflows: [.github/workflows/test.yml](../.github/workflows/test.yml) (~~weekly Sunday cron + manual~~ manual, once per plan, since `252-Test Runs.md`, ~~Linux only~~ Linux, Windows and macOS since `201-Cross-Platform Release Builds.md`, runs clippy + tests + snapshot suite ~~against lavapipe~~) and [.github/workflows/release-build.yml](../.github/workflows/release-build.yml) (manual-only, 4-OS native matrix). The decisions below all sit downstream of GitHub Actions pricing for private repos.

## Pricing context

Public repos: Actions is free. Private repos: per-plan quota with OS multipliers - **Linux 1x, Windows 2x, macOS 10x**. Free 2,000 min/mo, Pro/Team 3,000. A 5-minute macOS job burns 50 minutes of quota. Coollab is private until the public release (planned summer 2026 per `76-Website Deploy.md`), so the macOS 10x dominates schedule decisions.

## Release build: manual-only, no schedule

Chose `workflow_dispatch` only. Alternatives:

- **Daily**: ~345 quota-eq min per run (Linux 15 + Windows 30 + macOS-x86 150 + macOS-arm 150). × 30 days ≈ 10,350 min/mo - way over Pro/Team's 3,000.
- **Weekly**: ~1,380 min/mo, fits Pro/Team. But wasteful - releases are event-driven (blog post, Patreon demo, campaign milestone), not calendar-driven.

Manual lets us pay only when we actually mean to release.

## Test workflow: weekly, not nightly

~~Chose Sunday 02:00 UTC weekly (≈03:00 Paris in winter, 04:00 in summer - GitHub Actions cron is UTC-only with no DST awareness). Started as nightly, downgraded because [AGENTS.md](../AGENTS.md) and [.claude/commands/end-session-recap.md](../.claude/commands/end-session-recap.md) now require running the suite at the end of each meaningful session. CI is the safety net, not the primary gate. Weekly catches what slipped through session-end checks at a fraction of the quota.~~

~~The skip-if-quiet check (window matched to the schedule, 7 days) cuts further on weeks with no `src/` or `src-external/` activity.~~

No schedule any more: CI runs once per plan, dispatched at its last recap, and for a release; local runs cover only the tests a change can move (`252-Test Runs.md`).

## Snapshot tests in CI: lavapipe with ~~tolerance fallback~~ override references

Chose: install Mesa Vulkan drivers (`mesa-vulkan-drivers libvulkan1 vulkan-tools libgl1-mesa-dri`), run the snapshot suite with `WGPU_BACKEND=vulkan` to route wgpu through lavapipe (software Vulkan), strict-compare against existing `refs/`. ~~If pixels diverge from dev-GPU references, add per-pixel max-channel-diff + total-pixel-fraction tolerance to `src/tests/src/test_runner/image_comparison.rs` (the existing `// TODO(Tests)` already proposed this).~~

Alternatives rejected initially:

- **Skip snapshot suite in CI entirely.** The user explicitly pushed back on my initial pessimism. Visual regression is the highest-value test the project has.
- ~~**Parallel `refs-ci/` directory rendered from lavapipe.** Doubles maintenance - every visual change updates two ref sets. Would also require a `--refs <dir>` flag on the test runner. Tolerance is one ref set, one source of truth.~~ Reversed below.
- **Self-hosted GPU runner.** Operational overhead too high for a solo project.

### Evolution: naive tolerance -> SSIM -> override references

The "tolerance fallback" plan didn't survive contact with the data. First attempt shipped `--max-channel-diff 3 --max-pixel-diff-fraction 0.05` and got 53/112 of the previously-failing diffs to pass. The remaining 59 failed in two distinct clusters that the naive metric couldn't separate: "shifted blur" (visually identical, every pixel off by 7-26 channel values from sub-pixel rounding cascading through the shader) and "structurally different output" (raymarcher precision drift). Both look like "almost every pixel differs by a chunk" to a naive comparator. Bumping the thresholds high enough to absorb the shifted-blur case would also accept genuine regressions.

**Switched to SSIM** via the [`image-compare`](https://crates.io/crates/image-compare) crate. Compares per-channel SSIM averaged across R/G/B/A. ~~A small `ComparisonTolerance { min_ssim: f64 }` replaces the two old tolerance fields; defaults to `1.0` (strict) locally; CI sets `0.95+`.~~ (The global tolerance was later replaced by a hardcoded `DEFAULT_SSIM` const + a per-case `ssim` override - see *Evolution: override references -> deterministic renders + per-case SSIM* below.) SSIM scores shifted-blur cases >= 0.99 while real structural drift drops to < 0.7, cleanly separating the two clusters.

**Library choice: `image-compare` over `dssim-core`.** `dssim-core` offers multi-scale SSIM (more accurate, particularly on the flat/sparse images that confused vanilla SSIM at first - clouds and game_of_life scored near zero despite looking similar; the user later confirmed they ARE meaningfully different and SSIM had caught it) plus SIMD parallelization. Rejected because **dssim-core is AGPL-3.0**: linking against it would force Coollab itself under copyleft. Coollab's license isn't settled yet (see Obsidian `License` notes); pulling in an AGPL dep closes that door. `image-compare` is MIT, no strings.

Inline comment in [src/tests/src/compare_images.rs](../src/tests/src/compare_images.rs) records the constraint that `image-compare`'s gray SSIM API requires contiguous `GrayImage` planes, so we have to deinterleave each RGBA channel by copying - zero-copy isn't possible against that API.

### Evolution: ignore-list -> sparse override references (`refs-ci/`)

*Superseded by the "Evolution: override references -> deterministic renders + per-case SSIM" section below. ~~The `refs-ci/` folder, `--refs-override`, `--refs`, and global `--ssim` no longer exist.~~ The `refs-ci/` folder, `--refs` and the global `--ssim` no longer exist. **`--refs-override` was reintroduced in `152-Model Reference Sets.md` for a different job** - comparing the model tests against the upstream Khronos renders in `refs-gltf/` - and deliberately without the fallback-to-primary described below, since it is now a complete alternative set rather than a sparse overlay. The write-mode hard error below survived and was widened (it now also refuses `--preview`). The three subsections here are kept for history.*

Initial SSIM ship: `--min-ssim 0.85` + 13 `--ignore-file <stem>` entries for shaders that drift dramatically on lavapipe. Worked but the ignore-list was a smell - 13 shaders had zero CI coverage on the most important axis (visual output).

Replaced with the previously-rejected `refs-ci/` directory idea, refined: keep it **sparse**. The test runner takes `--refs-override <DIR>` (checked first, falls back to `--refs`); only shaders that genuinely render differently on lavapipe get a committed entry. Comparison for those shaders is now lavapipe-against-lavapipe, so we can crank `--min-ssim` up to 0.95+ and no shader is excluded. The sparseness also makes `refs-ci/` self-documenting: its contents are the canonical list of "shaders that aren't deterministic across renderers".

### Manual curation, not automated

Briefly built a `curate_refs_ci` bin (161 lines) plus a `regenerate-refs` workflow mode that auto-generated `refs-ci/` from a lavapipe CI run. Dropped both. At our scale (~13 divergent shaders today, expected growth of 1-2/year as new ISFs land), manual curation is cheap enough that the automation isn't worth its weight: download the `snapshot-diffs` artifact from a failed CI run, eyeball the `_new.png`, copy to `refs-ci/` dropping the `_new` suffix. The flow is documented in [src/tests/refs-ci/README.md](../src/tests/refs-ci/README.md).

### `--refs-override` + write modes is a hard error

CLI refuses `--refs-override` combined with `--update-refs` or `--create-refs`. The override folder is manually curated; auto-writing to it would silently break the convention. Considered "warn and write to primary" - rejected because silent flag-ignoring is a footgun. Fail-fast catches the mistake; the message tells the user how to refresh primary refs instead.

### Evolution: override references -> deterministic renders + per-case SSIM

*2026 July 12.* Reversed the whole per-renderer override approach. Deleted `refs-ci/` (its ~50 PNGs + README), the `--refs-override` and `--refs` flags, the `reference_override_dir` plumbing, and the write-mode hard-error check. Also deleted the global `--ssim` flag and the `ComparisonTolerance`/`STRICT` struct. Comparison is now: a hardcoded `const DEFAULT_SSIM: f64 = 0.98` in [compare_images.rs](../src/tests/src/compare_images.rs), overridable per-case by an `ssim: Option<f64>` on `TestCase` read from the sidecar JSON5 (`test_case.ssim.unwrap_or(DEFAULT_SSIM)`). CI's snapshot step is back to a bare `cargo run -p tests -- --verbose`.

Why the pendulum swung back to (nearly) the original single-ref-set idea: the premise changed. The `refs-ci/` design assumed some shaders are *inherently* non-deterministic across renderers, so it treated cross-renderer drift as a permanent fact to document. The `deterministic-tests` branch rejects that premise - it makes each shader render pixel-identically everywhere (replacing non-deterministic random/`sin`-hash tricks, etc.). Once a shader is deterministic, lavapipe produces the same image as a dev GPU, so a per-renderer override ref is dead weight, and the whole `--refs-override` machinery (plus its manual-curation flow and write-mode guard) is pure cost.

That leaves only the residual cases where a shader is deterministic *in logic* but still drifts imperceptibly from float-precision differences in the hardware (e.g. `multi_pass_gaussian_blur`, ~0.935 SSIM). Those don't justify a second ref set - a per-case `ssim` loosening the bar for that one test is far lighter and self-documents in the test's own sidecar (`deterministic/multi_pass_gaussian_blur.json5` -> `{ ssim: 0.93 }`). A test that can't be made deterministic *and* can't be covered by a reasonable per-case bar gets removed rather than kept on life-support.

Rejected alternatives (a future agent might re-propose either):
- **Keep `refs-ci/` for the residual drift cases.** Even sparse, it's a second ref set to regenerate on every visual change, plus the curation flow and the CLI surface. A per-case scalar carries none of that weight and lives next to the test it describes. Only worth reviving if a large class of tests turns out to be deterministic-in-logic-but-hardware-divergent - not the case at our scale.
- **Keep a global `--ssim` knob for ad-hoc runs.** Considered useful "in a pinch", but it muddies precedence against the per-case value and a dev can edit a sidecar or the const just as easily. Dropped to keep one mechanism.

Known open risk when this landed: with `refs-ci/` gone, CI compares every test against `refs/` at the 0.98 default, so any test not yet made deterministic fails until it's migrated to `deterministic/` or given its own `ssim` (10 such failures existed on the branch at the time - expected, being fixed).

*2026 July 30 - the cleanup actually finished.* The section above described the deletions as done, but only the *use* of the flags had been removed: `--refs`, `--refs-override` and their `Args` fields were still parsed (silently ignored, since `main` hardcoded `refs/`), the write-mode `verify_args` guard was still there, and CI still passed `--refs-override refs-ci` plus the by-then-deleted `--ssim 0.98` - which made the snapshot job fail at argument parsing, so **the weekly CI snapshot run had been broken since**. Two lessons, both about this doc rather than the design: a post-mortem written at decision time can drift ahead of the code, and a dead CLI flag is invisible until something depends on it. When deleting a flag, grep the workflows in the same change.

### Which lavapipe: the tests on ubuntu-24.04, the releases on 22.04

*2026 December 7.* The 2.0.0-alpha.1 run on `ubuntu-22.04` failed GPU conversions at random, a different few each run: its lavapipe (Mesa 23.2) gave a conversion its input back, where every hardware GPU and a current lavapipe convert. Tried first: a current Mesa on 22.04 from the kisak-mesa PPA (aeb292577), dropped within the day when the PPA stopped serving 22.04. Chose: the `tests` job runs on `ubuntu-24.04` and its own Mesa, with no third-party repository to break, while the release builds stay on 22.04 for its older glibc (`201-Cross-Platform Release Builds.md`). The test machine and the build machine differing is accepted: what the tests check is our rendering, not the binary's glibc. Rejected: moving the release builds to 24.04 too (the packages would no longer start on 22.04).

### Snapshot tests run in debug, not release

CI runs `cargo run -p tests` (no `--release`). Two reasons:

- **Cache reuse**: the clippy + `cargo test --workspace` steps earlier in the same job already populated `target/debug/`. Release would trigger a full second compile of wgpu/winit/naga (~8-10 min cold). Debug reuses the existing artifacts.
- **Catches more bugs**: `debug_assert!` fires, integer arithmetic panics on overflow instead of wrapping, backtraces aren't munged by optimization. Slower per-frame runtime is acceptable for a CI safety net.

## Cross-compile vs native matrix

Chose native matrix: ~~`ubuntu-latest`, `windows-latest`, `macos-13` (x86_64), `macos-14` (arm64). Each runner builds its own platform; FFmpeg comes from apt (Linux), brew (macOS), or the bundled Windows prebuilt in [src/packages/ffmpeg-prebuilt/](../src/packages/ffmpeg-prebuilt/).~~ `ubuntu-22.04`, `windows-latest`, and ~~`macos-14`~~ `macos-latest` building one universal app for both Mac architectures; FFmpeg is no longer built by default. See `201-Cross-Platform Release Builds.md`.

Rejected: cross-compile everything from Linux. FFmpeg cross-compile is genuinely hard - would need bundled macOS prebuilts sourced via Homebrew bottle extraction or third-party prebuilts, plus a zigbuild/osxcross toolchain. The deeper analysis is in `68-xtask Build Wrapper.md` (FFmpeg env-var research) and `75-xtask Demoted to CI Only.md` (xtask scope decision).

## Skip-if-quiet: inclusion, not exclusion

Chose `git log --since='7 days ago' -- src/ src-external/`. First attempt used exclusion (`:(exclude)website ':(exclude)communication' ':(exclude)obsidian-vault' ...`); the user pointed out exclusion is fragile - any new top-level folder triggers false-positive runs until somebody remembers to add it to the list. Inclusion is robust because the set of folders that can affect test output is small and stable: the workspace (`src/`) plus path-deps (`src-external/wgpu`'s naga and `src-external/egui-snarl`, wired in via [src/Cargo.toml](../src/Cargo.toml) and [src/apps/editor/Cargo.toml](../src/apps/editor/Cargo.toml)).

## Submodule handling

The workspace path-deps live inside `src-external/wgpu` (naga) and `src-external/egui-snarl`, so we need those submodules initialized. (The `egui-snarl` submodule is gone since `175-Node Graph Canvas.md`; the workflows now init `src-external/assimp` and `src/packages/egui-noodle` alongside wgpu, on the same selective-init rule.) The repo also has a third submodule, the private `obsidian-vault/Coollab/private-notes`, which the workspace doesn't need.

Chose: keep `submodules: false` on `actions/checkout@v4`, then explicitly `git submodule update --init --recursive` on just the paths the workspace needs. Selective init is unambiguous - we pull exactly what the workspace needs and nothing more.

Untested alternative: `submodules: true` might just work via the default `GITHUB_TOKEN`. The Cloudflare-specific failure documented in `76-Website Deploy.md` was about Cloudflare's clone token not propagating to submodule fetches, which doesn't necessarily apply here. GitHub's docs suggest cross-repo private submodules need a PAT, but we didn't verify against `private-notes`. Selective init dodges the question either way.

## System libraries: plain apt, no caching

CI needs `libavcodec-dev libavformat-dev libavutil-dev libswscale-dev libswresample-dev libavdevice-dev libavfilter-dev` (FFmpeg), `mesa-vulkan-drivers libvulkan1 vulkan-tools libgl1-mesa-dri` (lavapipe), `libasound2-dev` (compile-time `cpal` dep), and `libblas3` (`dlopen`'d at runtime by Ubuntu's FFmpeg `libavfilter`; the binary fails to start without it).

Chose: plain `sudo apt-get update && sudo apt-get install -y --no-install-recommends ...` in both [test.yml](../.github/workflows/test.yml) and [release-build.yml](../.github/workflows/release-build.yml). ~30s of fresh download per run, no caching.

Rejected after multiple attempts: caching via [`awalsh128/cache-apt-pkgs-action@v1`](https://github.com/awalsh128/cache-apt-pkgs-action). Sequence of failures:

1. First attempt failed at runtime with `libblas.so.3: cannot open shared object file` - even though `libblas3` was in the package list. Hypothesis: the cached install state was missing `libblas3` because we'd added it after a prior cache snapshot.
2. Added `execute_install_scripts: true` (the action's flag for re-running postinst on cache restore - `libblas3` uses `update-alternatives` to create the `/usr/lib/x86_64-linux-gnu/libblas.so.3` symlink). Still failed.
3. Bumped `version: 2.0` to force the cache key to invalidate. Still failed.

Plain apt sidesteps every cache-restore edge case: the install runs naturally with all postinst scripts firing. The 30s cost is negligible for a weekly job, and any future system-lib addition is one line in the apt invocation - no version bumps, no postinst worries, no third-party action to debug.