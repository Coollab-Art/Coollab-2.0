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

### On Linux/macOS

Install via your package manager:

```bash
# Debian/Ubuntu
sudo apt install cmake pkg-config libasound2-dev

# macOS
brew install cmake
```

What each piece is for:
- `cmake` - builds assimp (the 3D model importer) from source.
- `pkg-config` - used by Rust build scripts to locate system libraries. Linux only.
- `libasound2-dev` - ALSA development headers, required by `cpal` (audio capture) at compile time. Linux only; macOS uses CoreAudio.

### On Windows

Nothing more to install.

## Optional: video playback

The video player node is behind the `video` cargo feature (`cargo run -p editor --features video`), off by default while video playback is being reworked. It needs FFmpeg:

- **Linux** (FFmpeg 5.1 or newer, so Ubuntu 24.04+ / Debian 12+): `sudo apt install libavformat-dev libavcodec-dev libavfilter-dev libavdevice-dev libavutil-dev libswresample-dev libswscale-dev libblas3`. `libblas3` is dlopen'd at startup by Ubuntu's `libavfilter`: compiling works without it, running does not.
- **macOS**: `brew install ffmpeg pkg-config`.
- **Windows**: `ffmpeg-prebuilt` ships a bundled FFmpeg, but cargo needs pointing at it. Either build through `cargo xtask <command>`, which sets `FFMPEG_DIR` for you, or set it once in PowerShell from the repo root and restart your computer:

  ```powershell
  [Environment]::SetEnvironmentVariable('FFMPEG_DIR', (Resolve-Path .\src\packages\ffmpeg-prebuilt).Path, 'User')
  ```
