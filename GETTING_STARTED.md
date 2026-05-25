# Contributing to Coollab

Project conventions, common commands, coding guidelines, architecture, and gotchas live in [AGENTS.md](AGENTS.md). This file holds first-time setup steps that you only need once.

## Clone with submodules

```
git clone --recursive <repo>
```

If you already cloned without `--recursive`:

```
git submodule update --init --recursive
```

## Dependencies

On Linux/macOS, install via your package manager:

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

On Windows, `ffmpeg-prebuilt` ships a bundled FFmpeg — you don't have to install anything, but you do need to point cargo at it once. From the repo root, in PowerShell:

```powershell
[Environment]::SetEnvironmentVariable('FFMPEG_DIR', (Resolve-Path .\src\packages\ffmpeg-prebuilt).Path, 'User')
```

Then restart your computer (a new shell isn't enough - rust-analyzer also needs the new env var, so the restart is the simplest way). After that, plain `cargo build` / `cargo run` work everywhere.

If you skip this step, the first build will fail with a friendly message from `ffmpeg-prebuilt`'s build script telling you the exact command to run.