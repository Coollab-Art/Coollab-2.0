use super::VIDEO_FILE_EXTENSIONS;
use std::collections::HashSet;

/// The demuxers that read a file by probing its content, claiming no extension of it, by the
/// extensions they read. By their registered names: configure's `mpegps` is `mpeg`.
const PROBING_DEMUXERS: &[(&str, &str)] = &[
    ("mpg", "mpeg"),
    ("mpeg", "mpeg"),
    ("ogv", "ogg"),
    ("wmv", "asf"),
];

/// The FFmpeg we build enables its demuxers one by one (`build-ffmpeg.sh`): an extension listed
/// as a video with no demuxer reading it is a file recognised as a video that never plays.
#[test]
fn every_video_file_extension_has_a_demuxer() {
    let demuxers: Vec<_> = ::ffmpeg::format::format::list_demuxers().collect();
    let names: HashSet<&str> = demuxers.iter().map(|demuxer| demuxer.name()).collect();
    let claimed: HashSet<String> = demuxers
        .iter()
        .flat_map(|demuxer| demuxer.extensions())
        .map(str::to_lowercase)
        .collect();
    let unread: Vec<_> = VIDEO_FILE_EXTENSIONS
        .iter()
        .filter(|extension| {
            let probed_by = PROBING_DEMUXERS
                .iter()
                .find(|(probed, _)| probed == *extension)
                .map(|(_, demuxer)| *demuxer);
            !claimed.contains(**extension) && !probed_by.is_some_and(|name| names.contains(name))
        })
        .collect();
    assert!(
        unread.is_empty(),
        "no demuxer reads {unread:?}; the demuxers are {names:?}, claiming {claimed:?}"
    );
}
