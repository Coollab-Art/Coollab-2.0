How Coollab gets from a commit to a user's machine on [[Windows]], [[macOS]] and [[Linux]]: the 3-OS CI and the release packages. Settled in `201-Cross-Platform Release Builds.md`; open items only below.

- The first runs haven't happened yet: they need the current work committed and pushed.
	- `test.yml` dispatched on `editor`: the first Windows (WARP) and macOS (Metal) snapshot runs. Triage every per-backend difference with the user before touching references.
	- Whether `compiler/build.rs`'s Draco search fixes the Linux `could not find native static library 'draco'` failure, or at least says why (see [[Assimp]]).
	- `release-build.yml`: the universal macOS build (does assimp cross-compile to x86_64?), notarization, the Flatpak bundle (metainfo validation), the tarball's `install.sh` on GNOME Wayland (menu entry + taskbar icon).
- Copy the Apple signing secrets from the v1 repo into Coollab-2.0. Only a workflow of `Coollab-Art/Coollab` can read them, so:
	- a fine-grained PAT (Coollab-2.0 only, Secrets: read and write, 1-day expiry), saved in the v1 repo as `SECRETS_COPY_TOKEN`
	- a workflow on a branch `copy-secrets-to-coollab-2`, triggered on push, piping each of the 6 secrets (names in `release-build.yml`'s header) through stdin into `gh secret set --repo Coollab-Art/Coollab-2.0`
	- then delete the branch, the run and its logs, the PAT and `SECRETS_COPY_TOKEN`
- Watch the Actions quota over the first month: weekly 3-OS runs with macOS at 10x may get close to the private plan's limit.
- Per-push CI once the repo is public and minutes are free.
- Flathub listing at the public release: build from source (cargo deps vendored with `flatpak-cargo-generator`), and verify the `coollab-art.com` domain.
- [[NDI]] inside the Flatpak: the system `libndi.so` isn't visible from the sandbox. Bundle the NDI runtime (license permitting?) or document a `--filesystem` override?
- Windows code signing, so SmartScreen stops warning about an "unknown publisher" - e.g. Azure Trusted Signing?
- A layered Icon Composer `.icon` for macOS 26 (Liquid Glass). Needs the Mac GUI app; the squircle `.icns` already avoids the grey plate.
- Project files: extension, icon and file association, owned by the [[Launcher]] (it picks the Coollab version a project needs), once the extension is decided.
- `deploy-website.yml` still uses `actions/checkout@v4` and `actions/setup-node@v4` (Node 20, forced onto Node 24 with a warning). Bump them when the website deploy can be watched.
