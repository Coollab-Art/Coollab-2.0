---
description: Update dependencies and our forks - changelog per dependency, what we could adopt, then apply what the user picks
disable-model-invocation: true
---

Run by hand; a SessionStart hook (`.claude/hooks/update_deps_reminder.py`) reminds once the last run is over 30 days old. The report lives in the conversation only: we decide together and act on it right away, nothing is written down besides the code changes.

Every cargo call runs from `src/`. The npm side (`website/`, `src/tests/isf-reference-compare/`) is out of scope. Why the workflow is shaped this way: `203-Dependency Updates.md`.

## 1. Inventory

Collect what is outdated, without changing anything:

- **Direct Rust dependencies**: `cargo upgrade --dry-run --incompatible` (from `cargo-edit`; if missing, `cargo install cargo-edit`). It covers `[workspace.dependencies]` and every member, so non-workspace deps show up too. It treats the renamed `ffmpeg = {package = "ffmpeg-the-third"}` as pinned and skips it - check that one with `--pinned`, or against FFmpeg below.
- **Lockfile-only bumps**: `cargo update --dry-run`. These are semver-compatible and mostly transitive - give a count and the names, no changelog.
- **wgpu fork** (`src-external/wgpu`): `git fetch upstream --tags`, then the newest `v*` release tag against the base `trunk` sits on (`git describe --tags --abbrev=0 trunk`). The fork must match the crates.io `wgpu` version (`guidelines/glsl.md`), so it moves only together with `wgpu`.
- **assimp fork** (`src-external/assimp`): `git fetch upstream` and `git fetch killian`; how far `upstream/master` is past `git merge-base origin/trunk upstream/master`; which carried branches landed upstream (`gh pr list -R assimp/assimp --author killianguilland --state all`); whether Killian pushed newer versions of them (`killian/<branch>` vs `origin/<branch>`); the assimp version `asset-importer-sys` binds against (`assimp-version.txt` in its registry source).
- **FFmpeg**: the bundled version is in `src/packages/ffmpeg-prebuilt/include/libavutil/ffversion.h`; compare with the latest release on BtbN/FFmpeg-Builds.
- **GitHub Actions**: major versions of each `uses:` in `.github/workflows/*.yml`.
- **Toolchain**: the `channel` pinned in `src/rust-toolchain.toml` against the latest stable (`rustup check`). CI uses the pin too, so a new stable only reaches it through this command.

## 2. Changelogs and assessment

For each direct dependency (or coupled group) with a new version, read the changelog between our version and the new one:

- `cargo fetch` first, then the `CHANGELOG.md` in `~/.cargo/registry/src/*/<crate>-<new version>/`. Fall back to `gh release list`/`gh release view -R <owner>/<repo>`. For the forks, read upstream's changelog between the two bases.
- Report coupled dependencies as one entry: `wgpu` + naga fork; `egui` / `egui-wgpu` / `egui-winit` / `egui_extras` / `egui_dock` / `egui_kittest` / `eframe`; `winit` with `egui-winit`; FFmpeg + `ffmpeg-the-third` (a new FFmpeg major needs the `ffmpeg-the-third` release whose `+ffmpeg-X.Y` build metadata matches, see `src/packages/ffmpeg-prebuilt/README.md`); `tokio` / `axum` / `tower` / `rmcp`; assimp fork + `asset-importer`.

Each entry gives:

- **Version jump.**
- **Breaking changes that touch us** - grep our actual usage, don't relist every breaking change.
- **Fixes for things we work around.**
- **New features worth adopting**, each with where it would replace or improve our code.
- **A recommendation**: take now, take later (say what we are waiting for), or skip.

The cross-reference is the point of this step: grep our `HACK(`/`TODO(` comments and the vault notes on the dependency's topic, so "egui adds X" lands next to "our HACK in `editor/...` works around the lack of X", and a fixed upstream bug next to the workaround we can delete. Skip entries with nothing to say beyond the version jump - list them in one line at the end.

Then **stop and let the user decide**.

## 3. Apply

In this order, building (`cargo build`) after each group and fixing breakage before the next one:

1. The toolchain (the new `channel` in `src/rust-toolchain.toml`) and `cargo update`, built together: each rebuilds almost everything, so one build covers both. Fix the toolchain's new warnings (CI denies them), deprecations included.
2. Each chosen major bump, one coupled group at a time: `cargo upgrade --incompatible -p <crate>...`. These builds are incremental, and one per group says which bump broke what.
3. FFmpeg: `python src/packages/ffmpeg-prebuilt/update.py <major.minor>`, then the matching `ffmpeg-the-third`. It only builds with `runtime`'s `video` feature, so build that too.
4. GitHub Action version bumps, which need no build.

A bump that brings in a new crate goes through the dependency rules of `guidelines/GENERAL.md` - check its license (`cargo tree -e normal -i <crate>`), copyleft is not acceptable.

## 4. Forks

The user has authorized creating commits in the fork submodules and pushing to the `Coollab-Art` forks (never to the main repo, where the bumped submodule pointer is left for the user to stage). Push with `--force-with-lease` only.

**wgpu** (`origin` = Coollab-Art/wgpu, `upstream` = gfx-rs/wgpu). Our patches are the `glsl-in/*` (GLSL frontend) and `valid/*` (validator) branches, one commit each on top of a release tag, kept ready to be sent upstream as PRs (each recorded in its post-mortem: `42-Naga GLSL Fixes Upstreamed.md`, `304-Naga Pointer Arguments.md`, ...) - so rebase, never merge upstream into them:

1. The target tag is exactly the crates.io `wgpu` version chosen in step 3.
2. `git rebase --onto <new tag> <old tag> <branch>` for each patch branch. Drop a branch whose change upstream now has (`git cherry`, or the upstream changelog), and remove its mentions in its post-mortem and the vault.
3. Rebuild `trunk`: `git checkout -B trunk <new tag>`, then `git merge --no-ff <branch>` for each remaining patch branch.
4. `RUST_MIN_STACK=33554432 cargo test -p naga` from `src-external/wgpu` (the stack size is for an unrelated upstream test that overflows on Windows debug, `guidelines/glsl.md`).
5. Push the branches and `trunk`.

**assimp** (`origin` = Coollab-Art/assimp, `upstream` = assimp/assimp, `killian` = killianguilland/assimp, whose branches are the PRs we carry). Same scheme as wgpu, on `upstream/master`:

1. Take Killian's version of a carried branch when it is newer than ours, and drop the branches that landed upstream.
2. Rebase each remaining branch onto `upstream/master`, rebuild `trunk` from them, and push.
3. `asset-importer-sys` generates its bindings against the version in its `assimp-version.txt`, so an upstream C API change shows up as a build or a 3D-import failure: build, then run the test groups that import meshes. Building assimp is a slow CMake rebuild - say so before starting.
4. When every carried branch is upstream and `asset-importer` vendors an assimp that has them, propose dropping the submodule and `ASSIMP_DIR` (`src/.cargo/config.toml`) altogether.

## 5. Adopt

Implement the adoptions the user agreed to, as ordinary work under the usual guidelines - deleting the workarounds the new versions make obsolete included.

## 6. Verify

- `cargo clippy` (the `/end-session-recap` run counts).
- The snapshot suite only for the groups a bump can move pixels in (`wgpu`, naga, `image`, `glsl-lang`, `egui` for UI tests) - name the reason before launching it.
- `python scripts/check_browser_build.py` when a crate the Player needs was bumped.

## 7. Close

1. Write today's date (`YYYY-MM-DD`) into `.claude/dependencies-updated-on`, which resets the reminder.
2. Delete the build artifacts the update made obsolete: `cargo sweep --installed` from `src/` (`cargo install cargo-sweep` if missing) removes everything built by a toolchain that is no longer installed, so run `rustup toolchain uninstall <old version>` first when the pin moved. Cargo never deletes stale artifacts by itself, which is how `target/` grows past 100 GB.
3. Sweep docs and notes for the old version numbers of what was bumped (`grep -rn "<old version>"` over `guidelines/`, `post-mortems/`, `obsidian-vault/`, `AGENTS.md`, crate READMEs) and fix them.
4. Run `/end-session-recap`.
