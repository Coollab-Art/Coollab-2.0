#!/usr/bin/env bash
# Builds the minimal LGPL FFmpeg Coollab ships (`build-ffmpeg.yml`): shared
# libraries of avutil, avcodec, avformat and swscale, decoding the video files
# `video_file_extensions` lists, with dav1d (BSD) for AV1.
#
# Usage: build-ffmpeg.sh <ffmpeg source> <dav1d prefix> <install prefix> [configure arguments...]
set -euo pipefail

source_dir=$1
dav1d_prefix=$2
install_prefix=$3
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
    --disable-avdevice --disable-avfilter --disable-swresample \
    --enable-protocol=file \
    --enable-libdav1d --enable-decoder=libdav1d \
    --enable-decoder=h264,hevc,vp8,vp9,prores,mpeg1video,mpeg2video,mpeg4,h263,msmpeg4v1,msmpeg4v2,msmpeg4v3,wmv1,wmv2,wmv3,vc1,theora,flv,mjpeg \
    --enable-demuxer=mov,matroska,avi,mpegps,mpegvideo,ogg,asf,flv,m4v,h264,hevc \
    --enable-parser=h264,hevc,vp8,vp9,av1,mpeg4video,mpegvideo,vc1,mjpeg \
    "$@"
make -j"$(getconf _NPROCESSORS_ONLN)"
make install
