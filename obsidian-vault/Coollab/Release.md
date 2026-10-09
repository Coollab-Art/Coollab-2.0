How Coollab gets from a commit to a user's machine on [[Windows]], [[macOS]] and [[Linux]]: the 3-OS CI and the release packages. Settled in `201-Cross-Platform Release Builds.md`; open items only below.

- The first `release-build.yml` run, once `test.yml` is green on all three OSes for one commit (that run is its gate):
	- the universal macOS build (does assimp cross-compile to x86_64?), notarization, the Flatpak bundle (metainfo validation), the tarball's `install.sh` on GNOME Wayland (menu entry + taskbar icon).
- Watch the Actions quota over the first month: weekly 3-OS runs with macOS at 10x may get close to the private plan's limit.
- Per-push CI once the repo is public and minutes are free.
- Flathub listing at the public release: build from source (cargo deps vendored with `flatpak-cargo-generator`), and verify the `coollab-art.com` domain.
- [[NDI]] inside the Flatpak: the system `libndi.so` isn't visible from the sandbox. Bundle the NDI runtime (license permitting?) or document a `--filesystem` override?
- Windows code signing, so SmartScreen stops warning about an "unknown publisher" - e.g. Azure Trusted Signing?
- A layered Icon Composer `.icon` for macOS 26 (Liquid Glass). Needs the Mac GUI app; the squircle `.icns` already avoids the grey plate.
- Project files: extension, icon and file association, owned by the [[Launcher]] (it picks the Coollab version a project needs), once the extension is decided.
- `static-dxc`'s build downloads a prebuilt DXC library from a third-party GitHub repo (`DouglasDwyer/mach-dxcompiler`, through `mach-dxcompiler-rs`), at every clean Windows release build. Mirror it, or pin its checksum, if that repo ever looks unmaintained?
