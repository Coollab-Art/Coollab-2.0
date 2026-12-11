#!/usr/bin/env bash
# Writes into the folder $1 the license notices every package ships: our own license,
# the crates' (cargo-about, see src/about.toml), the native libraries we link
# statically, and FFmpeg's, which we ship as shared libraries (LGPL), with where its
# source and our configure line are. Run by each build job of release-build.yml, alongside its build.
set -euo pipefail

root=$(git rev-parse --show-toplevel)
mkdir -p "$1/licenses"
out=$(cd "$1" && pwd)

(cd "$root/src" && cargo about generate -c about.toml about.hbs -o "$out/THIRD_PARTY_LICENSES.html")
cp "$root/LICENSE" "$out/LICENSE.txt"
cp "$root/LICENSE-GPL-3.0" "$out/LICENSE-GPL-3.0.txt"
cp "$root/src-external/assimp/LICENSE" "$out/licenses/assimp.txt"
cp "$root/src-external/assimp/contrib/draco/LICENSE" "$out/licenses/draco.txt"
cp "$root/src/apps/editor/res/fonts/NotoColorEmoji-LICENSE.txt" "$out/licenses/noto-color-emoji.txt"
cp "$root/src/packages/ffmpeg-prebuilt/licenses/ffmpeg.txt" "$out/licenses/ffmpeg.txt"
cp "$root/src/packages/ffmpeg-prebuilt/licenses/dav1d.txt" "$out/licenses/dav1d.txt"
cp "$root/src/packages/ffmpeg-prebuilt/SOURCE.txt" "$out/licenses/ffmpeg-source.txt"
