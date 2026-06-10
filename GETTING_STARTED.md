# Contributing to Coollab

Project conventions, common commands, coding guidelines, architecture, and gotchas live in [AGENTS.md](AGENTS.md), **please go read it**.
This file holds first-time setup steps that you only need once.

## Clone with submodules

```
git clone --recursive <repo>
```

If you already cloned without `--recursive`:

```
git submodule update --init --recursive
```

## Dependencies

### On Linux/macOS

Install via your package manager:

```bash
# Debian/Ubuntu
sudo apt install pkg-config \
    libavformat-dev libavcodec-dev libavfilter-dev libavdevice-dev libavutil-dev libswresample-dev libswscale-dev \
    libasound2-dev \
    libblas3

# macOS
brew install ffmpeg pkg-config
```

What each piece is for:
- `pkg-config` — used by Rust build scripts to locate system libraries.
- `libav*-dev` / `ffmpeg` — video and audio decoding (consumed by `ffmpeg-sys-the-third`).
- `libasound2-dev` — ALSA development headers, required by `cpal` (audio capture) at compile time. Linux only; macOS uses CoreAudio.
- `libblas3` — BLAS runtime library, dlopen'd at startup by a transitive dep. Compile works without it; running the editor or tests does not. Linux only.

### On Windows

`ffmpeg-prebuilt` ships a bundled FFmpeg — you don't have to install anything, but you do need to point cargo at it once. From the repo root, in PowerShell:

```powershell
[Environment]::SetEnvironmentVariable('FFMPEG_DIR', (Resolve-Path .\src\packages\ffmpeg-prebuilt).Path, 'User')
```

Then restart your computer.