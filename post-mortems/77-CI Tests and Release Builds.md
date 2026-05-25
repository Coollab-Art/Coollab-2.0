# 77-CI Tests and Release Builds

*2026 May 25*

Shipped two GitHub Actions workflows: [.github/workflows/test.yml](../.github/workflows/test.yml) (weekly Sunday cron + manual, Linux only, runs clippy + tests + snapshot suite against lavapipe) and [.github/workflows/release-build.yml](../.github/workflows/release-build.yml) (manual-only, 4-OS native matrix). The decisions below all sit downstream of GitHub Actions pricing for private repos.

## Pricing context

Public repos: Actions is free. Private repos: per-plan quota with OS multipliers — **Linux 1x, Windows 2x, macOS 10x**. Free 2,000 min/mo, Pro/Team 3,000. A 5-minute macOS job burns 50 minutes of quota. Coollab is private until the public release (planned summer 2026 per `76-Website Deploy.md`), so the macOS 10x dominates schedule decisions.

## Release build: manual-only, no schedule

Chose `workflow_dispatch` only. Alternatives:

- **Daily**: ~345 quota-eq min per run (Linux 15 + Windows 30 + macOS-x86 150 + macOS-arm 150). × 30 days ≈ 10,350 min/mo — way over Pro/Team's 3,000.
- **Weekly**: ~1,380 min/mo, fits Pro/Team. But wasteful — releases are event-driven (blog post, Patreon demo, campaign milestone), not calendar-driven.

Manual lets us pay only when we actually mean to release.

## Test workflow: weekly, not nightly

Chose Sunday 02:00 UTC weekly (≈03:00 Paris in winter, 04:00 in summer — GitHub Actions cron is UTC-only with no DST awareness). Started as nightly, downgraded because [AGENTS.md](../AGENTS.md) and [.claude/commands/end-session-recap.md](../.claude/commands/end-session-recap.md) now require running the suite at the end of each meaningful session. CI is the safety net, not the primary gate. Weekly catches what slipped through session-end checks at a fraction of the quota.

The skip-if-quiet check (window matched to the schedule, 7 days) cuts further on weeks with no `src/` or `src-external/` activity.

## Snapshot tests in CI: lavapipe with tolerance fallback

Chose: install Mesa Vulkan drivers (`mesa-vulkan-drivers libvulkan1 vulkan-tools libgl1-mesa-dri`), run the snapshot suite with `WGPU_BACKEND=vulkan` to route wgpu through lavapipe (software Vulkan), strict-compare against existing `refs/`. If pixels diverge from dev-GPU references, add per-pixel max-channel-diff + total-pixel-fraction tolerance to `src/apps/tests/src/image_comparison.rs` (the existing `// TODO(Tests)` already proposed this).

Alternatives rejected:

- **Skip snapshot suite in CI entirely.** The user explicitly pushed back on my initial pessimism. Visual regression is the highest-value test the project has.
- **Parallel `refs-ci/` directory rendered from lavapipe.** Doubles maintenance — every visual change updates two ref sets. Would also require a `--refs <dir>` flag on the test runner. Tolerance is one ref set, one source of truth.
- **Self-hosted GPU runner.** Operational overhead too high for a solo project.

## Cross-compile vs native matrix

Chose native matrix: `ubuntu-latest`, `windows-latest`, `macos-13` (x86_64), `macos-14` (arm64). Each runner builds its own platform; FFmpeg comes from apt (Linux), brew (macOS), or the bundled Windows prebuilt in [src/packages/ffmpeg-prebuilt/](../src/packages/ffmpeg-prebuilt/).

Rejected: cross-compile everything from Linux. FFmpeg cross-compile is genuinely hard — would need bundled macOS prebuilts sourced via Homebrew bottle extraction or third-party prebuilts, plus a zigbuild/osxcross toolchain. The deeper analysis is in `68-xtask Build Wrapper.md` (FFmpeg env-var research) and `75-xtask Demoted to CI Only.md` (xtask scope decision).

## Skip-if-quiet: inclusion, not exclusion

Chose `git log --since='7 days ago' -- src/ src-external/`. First attempt used exclusion (`:(exclude)website ':(exclude)communication' ':(exclude)obsidian-vault' ...`); the user pointed out exclusion is fragile — any new top-level folder triggers false-positive runs until somebody remembers to add it to the list. Inclusion is robust because the set of folders that can affect test output is small and stable: the workspace (`src/`) plus path-deps (`src-external/wgpu`'s naga and `src-external/egui-snarl`, wired in via [src/Cargo.toml](../src/Cargo.toml) and [src/apps/editor/Cargo.toml](../src/apps/editor/Cargo.toml)).

## Submodule handling

The workspace path-deps live inside `src-external/wgpu` (naga) and `src-external/egui-snarl`, so we need those submodules initialized. The repo also has a third submodule, the private `obsidian-vault/Coollab/private-notes`, which the workspace doesn't need.

Chose: keep `submodules: false` on `actions/checkout@v4`, then explicitly `git submodule update --init --recursive src-external/wgpu src-external/egui-snarl`. Selective init is unambiguous — we pull exactly what the workspace needs and nothing more.

Untested alternative: `submodules: true` might just work via the default `GITHUB_TOKEN`. The Cloudflare-specific failure documented in `76-Website Deploy.md` was about Cloudflare's clone token not propagating to submodule fetches, which doesn't necessarily apply here. GitHub's docs suggest cross-repo private submodules need a PAT, but we didn't verify against `private-notes`. Selective init dodges the question either way.