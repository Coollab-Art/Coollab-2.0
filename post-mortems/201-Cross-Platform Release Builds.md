# Cross-Platform Release Builds

*2026 October 9*

*Status: implemented, not yet run in CI. The first `test.yml` and `release-build.yml` runs will confirm the per-backend snapshots, the universal macOS build and the Flatpak bundle.*

The question was whether Coollab runs on Windows, Linux and macOS out of the box, and whether CI checks that. It didn't. `test.yml` ran on Linux only, and had been red since early September: the 09-27 and 10-04 runs were skip-if-quiet runs that built nothing yet reported green. `release-build.yml` had never run, and its `macos-13` runner had been retired. The Windows artifact left out the FFmpeg DLLs. The Linux and macOS binaries linked the build machine's FFmpeg. Nothing was signed. An installed editor looked for its node files in the source checkout. This session added a 3-OS test matrix and release packages that work on a clean machine. The design continues `77-CI Tests and Release Builds.md`.

## Alternatives considered

**Weekly 3-OS runs, vs. per-push runs.** Per-push on all three OSes is the best coverage, but the repo is private, and macOS minutes count 10x (Windows 2x) against the Actions quota. The user chose to keep the weekly cron and manual dispatch, now as a matrix. A cheaper middle ground was also rejected: a Linux-only job on every push, next to the weekly matrix. Per-push CI comes back once the repo is public and minutes are free.

**Snapshots on all three OSes, vs. build + unit tests only on Windows and macOS.** Building only proves the code compiles. The snapshot suite is the only proof that Coollab renders the same everywhere: lavapipe on Linux, WARP (the DX12 software adapter) on Windows, the runner's Metal device on macOS, the same setups wgpu's own CI uses. The accepted risk: some references may need a per-backend tolerance, triaged with the user rather than refreshed.

**Skip-if-quiet as its own job.** The check used to be a step, so a quiet week produced a green run that tested nothing. That is how the September regression stayed hidden behind two "successes". As a separate job that the matrix `needs`, a quiet week shows its test jobs as *skipped*. The release gate relies on telling those apart.

**A release requires a green 3-OS run of the exact commit.** The user asked that a release never ship untested code, and that the suites rerun whenever anything changed since their last run. Matching the commit SHA is that rule: a new commit has no green run yet. `release-build.yml` first looks for a `test.yml` run on `github.sha` where all three matrix jobs passed (not merely a successful run). When there is none, it calls `test.yml` through `workflow_call` before building.

**One universal macOS app built on Apple Silicon, vs. an Intel runner.** `macos-13` is retired. The user first picked `macos-15-intel`, GitHub's last Intel image. Instead, both architectures are built on `macos-14` (the `cmake` crate sets `CMAKE_OSX_ARCHITECTURES` per target, so assimp cross-compiles) and merged with `lipo`. That saves a second 10x job, and users get one download instead of choosing an architecture. The risk, that the C++ build doesn't cross-compile cleanly, surfaces at build time on the first run.

**Flatpak bundle + tarball, vs. AppImage.** v1 shipped an AppImage, and v1 users asked for Flatpak: "It has much wider adoption and more compatibility than AppImage. For context, the AppImage doesn't run on Alpine Linux." The reasons hold:
- An AppImage uses the host's glibc, so it can't run on musl distributions. A Flatpak brings its runtime.
- An AppImage installs no `.desktop` file. On Wayland that means no taskbar icon (the compositor finds icons through the `.desktop` file named after the window's app id), which is the likely cause of v1's broken Linux icon.
- Old-runtime AppImages fail on Ubuntu 24.04+, which no longer ships libfuse2.

I first recommended AppImage, believing Flatpak needed Flathub and so public source. That was wrong: CI can build a single-file `.flatpak` bundle today, and Flathub comes at the public release. The bundle repackages the binary built on `ubuntu-22.04` instead of compiling inside flatpak-builder, which would need every crate vendored offline (`flatpak-cargo-generator`). A bundle doesn't require building from source; Flathub will. The tarball, with an `install.sh` that adds the menu entry, covers distribution packagers and people who don't want Flatpak. Shipping all three formats was rejected as one more package to test every release.

**App id named after what the user sees, not the crate.** The user suggested putting "editor" in the id, since the Launcher and the Player will ship too. The user-facing app is called Coollab (the executable is `Coollab`, while the crate stays `editor`), which is also how Flathub names apps (`org.blender.Blender`). So the ids are `com.coollab_art.Coollab`, then `.Launcher` and `.Player`. The underscore is Flathub's rule for a domain containing `-`. Apple bundle ids forbid `_`, so macOS uses `com.coollab-art.Coollab`. v1's `com.coollab.coollab` was dropped: we don't own `coollab.com`, and a new id lets v1 and v2 coexist.

**Version `2.0.0-alpha.1`.** The user proposed "alpha-1.0", with 2.0.0 reserved for the first official release. Cargo only accepts semver, and semver pre-release tags already say exactly that: `2.0.0-alpha.N`, then `-beta.N`, then `2.0.0`. That ordering also places it after v1's 1.7.x, which the Launcher will rely on. A version starting with "alpha" would sort below v1.

**FFmpeg behind an opt-in `video` feature, vs. commenting it out.** Video playback hasn't had its dedicated pass yet, and bundling FFmpeg on Linux and macOS is a project of its own. The user offered to comment it out. A feature keeps the code compiled, through a Linux CI clippy step with `--features video`, instead of letting it rot unseen. `ffmpeg-prebuilt` moved to the workspace's `exclude`: as a member, `--workspace` would build it, and its build script fails wherever FFmpeg isn't set up. An instantiated video node returns "disabled for now"; in debug builds the message also says how to turn it back on.

**Icons regenerated from full-resolution masters, a different master per platform.** Windows, Linux and the window icon use the *fit* master, because those icons are expected to fill their square and Flathub rejects heavily padded icons. macOS uses the master on the brand's dark background, masked to Apple's rounded square inside the 824/1024 grid. macOS 26 puts any other icon on a grey plate of its own; the user chose the brand's dark background over a white plate or a transparent shape. `scripts/generate_icons.py` writes them all, and the outputs are committed.

**Project-file association belongs to the Launcher.** The user asked for the icon on project files too. Opening a project should pick the Coollab version that project needs, which only the Launcher knows. So the extension, its icon and the association wait for the Launcher, rather than being registered by whichever editor version was installed last.

**Reusing v1's Apple secrets through a workflow in the v1 repo.** The user has no Mac and getting the certificate had been painful, so re-exporting it was out. GitHub never shows a secret's value, but a workflow of the repo that owns the secret can read it. So a one-off workflow on a branch of `Coollab-Art/Coollab` pipes each value through stdin into `gh secret set --repo Coollab-Art/Coollab-2.0`. Org-level secrets would share one copy across both repos, but they need an org admin, and it wasn't clear whether a free plan exposes them to private repos.

**No console window in release, and a native error box instead.** The user agreed to `windows_subsystem = "windows"` for release builds. Without a console, a startup failure (no GPU, missing node files) would be silent, so it is also shown in an `rfd` message box, except in `--hidden` mode, where a dialog would block an automated client.

**An installed editor finds `res/` next to its executable, falling back to the checkout.** It looks in `../Resources/res` inside the `.app`, in `../share/coollab/res` on Linux (one layout for both the Flatpak's `/app` and the tarball), and in `./res` on Windows. Embedding the node files with `include_dir!` was rejected because it breaks live node editing and the library's folder watcher. The checkout fallback exists only for a release build run from `target/`.

**A full local release build to verify, skipped.** It costs a long single-threaded build and about 1 GB on the dev machine, and it would prove little: the icon, manifest and version info are embedded in debug builds too, and on this machine the checkout fallback hides whether the packaged path works. The first CI release run builds and packages it for real.
