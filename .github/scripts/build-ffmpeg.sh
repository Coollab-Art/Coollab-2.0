#!/usr/bin/env bash
# Builds the minimal LGPL FFmpeg Coollab ships (`build-ffmpeg.yml`): shared
# libraries of avutil, avcodec, avformat, swscale and swresample, decoding the
# video files `VIDEO_FILE_EXTENSIONS` lists (`runtime/src/operations/op_video_player/mod.rs`),
# with dav1d (BSD) for AV1, and the common audio files.
#
# Usage, from the repository root:
#   build-ffmpeg.sh fetch
#       clones FFmpeg $FFMPEG_TAG into `ffmpeg/` and dav1d $DAV1D_TAG into `dav1d/`
#   build-ffmpeg.sh dav1d <build dir> <install prefix> [meson options...]
#       builds dav1d as a static library
#   build-ffmpeg.sh ffmpeg <ffmpeg source> <dav1d prefix> <install prefix> [configure arguments...]
set -euo pipefail

fetch() {
    git clone --depth 1 --branch "$FFMPEG_TAG" https://github.com/FFmpeg/FFmpeg.git ffmpeg
    git clone --depth 1 --branch "$DAV1D_TAG" https://code.videolan.org/videolan/dav1d.git dav1d
}

dav1d() {
    local build_dir=$1 install_prefix=$2
    shift 2
    meson setup "$build_dir" dav1d --prefix="$install_prefix" --libdir=lib --buildtype=release \
        --default-library=static -Denable_tools=false -Denable_tests=false "$@"
    meson install -C "$build_dir"
}

ffmpeg() {
    local source_dir=$1 dav1d_prefix=$2 install_prefix=$3
    shift 3
    export PKG_CONFIG_PATH="$dav1d_prefix/lib/pkgconfig"
    cd "$source_dir"
    # What configure tried last, which its own message does not say.
    trap '[ -f ffbuild/config.log ] && tail -n 80 ffbuild/config.log' ERR
    ./configure \
        --prefix="$install_prefix" \
        --disable-gpl --disable-nonfree --disable-autodetect \
        --enable-shared --disable-static --enable-pic \
        --disable-programs --disable-doc --disable-network \
        --disable-everything \
        --disable-avdevice --disable-avfilter \
        --enable-protocol=file \
        --enable-libdav1d --enable-decoder=libdav1d \
        --enable-decoder=h264,hevc,vp8,vp9,prores,mpeg1video,mpeg2video,mpeg4,h263,msmpeg4v1,msmpeg4v2,msmpeg4v3,wmv1,wmv2,wmv3,vc1,theora,flv,mjpeg \
        --enable-demuxer=mov,matroska,avi,mpegps,mpegvideo,ogg,asf,flv,m4v,h264,hevc \
        --enable-parser=h264,hevc,vp8,vp9,av1,mpeg4video,mpegvideo,vc1,mjpeg \
        --enable-decoder=aac,aac_latm,mp3,mp3float,mp2,mp2float,flac,vorbis,opus,alac,pcm_s16le,pcm_s16be,pcm_s24le,pcm_s24be,pcm_s32le,pcm_f32le,pcm_f64le,pcm_u8,pcm_alaw,pcm_mulaw \
        --enable-demuxer=wav,mp3,flac,aac,aiff \
        --enable-parser=aac,aac_latm,mpegaudio,flac,vorbis,opus \
        "$@"
    make -j"$(getconf _NPROCESSORS_ONLN)"
    make install
}

command=$1
shift
case "$command" in
    fetch | dav1d | ffmpeg) "$command" "$@" ;;
    *)
        echo "unknown command: $command" >&2
        exit 2
        ;;
esac
