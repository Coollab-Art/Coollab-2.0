# Getting started

Project conventions, common commands, coding guidelines, architecture, and gotchas live in [AGENTS.md](AGENTS.md), **please go read it**.
This file holds first-time setup steps that you only need once.

## Clone with submodules

```
git clone <repo>
cd <repo folder>
git config submodule.obsidian-vault/Coollab/private-notes.update none
git submodule update --init --recursive
```

The `git config` line skips `private-notes`, a private repo of the maintainers' notes that a contributor has no access to and that the build doesn't need; without it, the submodule update fails on that repo. It is saved in your clone's `.git/config`, so later `git submodule update` runs skip it too. Don't use `git clone --recursive`: it tries to clone that repo before you get the chance to skip it.

## Dependencies

### Everywhere

**CMake 3.12 or newer**, on `PATH`. assimp is compiled from source, and Draco - the mesh compression we enable - is silently disabled by assimp below 3.12. A C++ compiler is needed too, which you already have on Linux/macOS and get with the "Desktop development with C++" workload of Visual Studio on Windows.

**FFmpeg**, which decodes videos and audio files, is fetched rather than installed - our own build, for your platform only:

```sh
python src/packages/ffmpeg-prebuilt/update.py   # python3 on Linux and macOS
```

Run it again whenever the build says the FFmpeg fetched is not the one pinned (after a pull that moved `release.json`). A build without it fails in `ffmpeg-sys-the-third`, or in `ffmpeg-prebuilt` with this same command as the fix.

**libclang**, which `ffmpeg-sys-the-third` reads FFmpeg's headers with (through `bindgen`). A build without it fails in `ffmpeg-sys-the-third` with "Cannot find clang". It comes with the Xcode command line tools on macOS; see below for Linux and Windows.

### On Linux/macOS

Install via your package manager:

```bash
# Debian/Ubuntu
sudo apt install cmake pkg-config libasound2-dev libclang-dev

# macOS
brew install cmake
```

What each piece is for:
- `cmake` - builds assimp (the 3D model importer) from source.
- `pkg-config` - used by Rust build scripts to locate system libraries. Linux only.
- `libasound2-dev` - ALSA development headers, required by `cpal` (audio capture and playback) at compile time. Linux only; macOS uses CoreAudio.
- `libclang-dev` - libclang, for `bindgen`. Linux only; macOS has it from Xcode.

### On Windows

**LLVM**, for libclang:

```powershell
winget install LLVM.LLVM
```

It installs into `C:\Program Files\LLVM`, where the build finds `libclang.dll` on its own; installed elsewhere, set `LIBCLANG_PATH` to its `bin` folder.

