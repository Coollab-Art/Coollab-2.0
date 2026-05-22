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

## FFmpeg

On Linux/MacOS, install FFmpeg + `pkg-config` via your package manager first:

```bash
# Debian/Ubuntu
sudo apt install pkg-config libavformat-dev libavcodec-dev libavfilter-dev libavdevice-dev libavutil-dev libswresample-dev libswscale-dev

# macOS
brew install ffmpeg pkg-config
```

On Windows, `ffmpeg-prebuilt` ships a bundled FFmpeg - you don't have to install anything, but you do need to point cargo at it once. From the repo root, in PowerShell:

```powershell
[Environment]::SetEnvironmentVariable('FFMPEG_DIR', (Resolve-Path .\src\packages\ffmpeg-prebuilt).Path, 'User')
```

Then restart your computer (a new shell isn't enough - rust-analyzer also needs the new env var, so the restart is the simplest way). After that, plain `cargo build` / `cargo run` work everywhere.

If you skip this step, the first build will fail with a friendly message from `ffmpeg-prebuilt`'s build script telling you the exact command to run.