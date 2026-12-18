use super::*;
use std::path::PathBuf;

const RATE: usize = DECODED_SAMPLE_RATE_IN_HERTZ as usize;

/// A 16-bit WAV of `channels`, as long as each other, at `rate_in_hertz`, in `folder`.
fn write_wav(folder: &Path, rate_in_hertz: u32, channels: &[Vec<f32>]) -> PathBuf {
    let frame_count = channels[0].len();
    let channel_count = channels.len() as u16;
    let data_size = (frame_count * channels.len() * 2) as u32;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_size).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&channel_count.to_le_bytes());
    bytes.extend_from_slice(&rate_in_hertz.to_le_bytes());
    bytes.extend_from_slice(&(rate_in_hertz * u32::from(channel_count) * 2).to_le_bytes());
    bytes.extend_from_slice(&(channel_count * 2).to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_size.to_le_bytes());
    for frame in 0..frame_count {
        for channel in channels {
            let sample = (channel[frame] * f32::from(i16::MAX)).round() as i16;
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
    }
    let path = folder.join(format!("{rate_in_hertz}_{channel_count}.wav"));
    std::fs::write(&path, bytes).unwrap();
    path
}

/// 2 s at `rate_in_hertz`: silence, then 0.5 from 1 s on.
fn step_at_one_second(rate_in_hertz: u32) -> Vec<f32> {
    let rate = rate_in_hertz as usize;
    (0..2 * rate)
        .map(|index| if index < rate { 0.0 } else { 0.5 })
        .collect()
}

fn assert_near(actual: f32, expected: f32) {
    assert!(
        (actual - expected).abs() < 0.01,
        "{actual} is not {expected}"
    );
}

#[test]
fn the_test_wav_is_decoded_at_the_decoded_rate() {
    let decoder = AudioDecoder::open(&crate::test_audio_file()).unwrap();
    assert_eq!(decoder.duration(), Some(Duration::from_secs(4)));
    let audio = DecodedAudio::decode(&crate::test_audio_file()).unwrap();
    let [left, right] = &audio.channels;
    // Resampled from 44.1 kHz: within a few samples of 4 s at the decoded rate.
    assert!(left.len().abs_diff(4 * RATE) < 8, "{} samples", left.len());
    assert_eq!(left.len(), right.len());
    // The sweeps go opposite ways.
    assert_ne!(left, right);
}

/// Resampled, a step stays where the file has it, at the same level.
#[test]
fn resampling_keeps_the_timing() {
    let folder = tempfile::tempdir().unwrap();
    let path = write_wav(folder.path(), 44_100, &[step_at_one_second(44_100)]);
    let [left, _] = DecodedAudio::decode(&path).unwrap().channels;
    assert!(left.len().abs_diff(2 * RATE) < 8, "{} samples", left.len());
    assert_near(left[RATE - 50], 0.0);
    assert_near(left[RATE + 50], 0.5);
    assert_near(left[2 * RATE - 100], 0.5);
}

#[test]
fn a_mono_file_feeds_both_channels() {
    let folder = tempfile::tempdir().unwrap();
    let path = write_wav(folder.path(), 48_000, &[vec![0.25; 4800]]);
    let [left, right] = DecodedAudio::decode(&path).unwrap().channels;
    assert_eq!(left, right);
    assert_near(left[2400], 0.25);
}

#[test]
fn a_file_of_more_channels_feeds_its_first_two() {
    let folder = tempfile::tempdir().unwrap();
    let channels = [vec![0.1; 4800], vec![0.2; 4800], vec![0.3; 4800]];
    let path = write_wav(folder.path(), 48_000, &channels);
    let [left, right] = DecodedAudio::decode(&path).unwrap().channels;
    assert_near(left[2400], 0.1);
    assert_near(right[2400], 0.2);
}

/// The first chunk after a seek starts at the sample asked for, even back after the end.
#[test]
fn a_seek_lands_on_the_sample_asked_for() {
    let folder = tempfile::tempdir().unwrap();
    let path = write_wav(folder.path(), 44_100, &[step_at_one_second(44_100)]);
    let mut decoder = AudioDecoder::open(&path).unwrap();
    while decoder.next_chunk().unwrap().is_some() {}

    for (seconds, level) in [(1.5, 0.5), (0.5, 0.0), (1.25, 0.5)] {
        decoder.seek(Duration::from_secs_f64(seconds)).unwrap();
        let chunk = decoder.next_chunk().unwrap().unwrap();
        assert_eq!(chunk.first_sample, (seconds * RATE as f64) as i64);
        assert_near(chunk.channels[0][10], level);
    }
}

/// Wherever a seek lands, what is decoded from there is what a decode from the file's start
/// decodes, to its end: a file not at the decoded rate is resampled in the same phase, so a loop
/// heard after a seek is the loop heard from the start, and as long.
#[test]
fn a_decode_after_a_seek_is_the_decode_from_the_start() {
    let whole = DecodedAudio::decode(&crate::test_audio_file()).unwrap();
    let mut decoder = AudioDecoder::open(&crate::test_audio_file()).unwrap();
    for seconds in [0.3, 1.2345, 3.9] {
        decoder.seek(Duration::from_secs_f64(seconds)).unwrap();
        let mut end = sample_index(Duration::from_secs_f64(seconds));
        while let Some(chunk) = decoder.next_chunk().unwrap() {
            assert_eq!(chunk.first_sample, end);
            let first = usize::try_from(chunk.first_sample).unwrap();
            for (decoded, whole) in chunk.channels.iter().zip(&whole.channels) {
                assert_eq!(
                    decoded[..],
                    whole[first..first + decoded.len()],
                    "at {seconds} s"
                );
            }
            end += chunk.channels[0].len() as i64;
        }
        assert_eq!(end, whole.channels[0].len() as i64, "from {seconds} s");
    }
}

/// A window reaching before the file's start is silence there, and always as long as asked.
#[test]
fn a_window_is_padded_before_the_start() {
    let audio = DecodedAudio::decode(&crate::test_audio_file()).unwrap();
    let length = Duration::from_millis(100);
    let at_start = audio.window_ending_at(0, length);
    assert!(at_start.iter().all(|channel| channel.len() == RATE / 10));
    assert!(at_start.iter().flatten().all(|sample| *sample == 0.0));

    let [left, _] = audio.window_ending_at(50_000_000, length);
    assert_eq!(left.len(), RATE / 10);
    assert!(left[..RATE / 20].iter().all(|sample| *sample == 0.0));
    // The kick starting the file.
    assert!(left[RATE / 20..].iter().any(|sample| sample.abs() > 0.1));
    assert_eq!(&left[RATE / 20..], &audio.channels[0][..RATE / 20]);
}

#[test]
fn a_file_of_no_audio_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("not_audio.wav");
    std::fs::write(&path, b"not a sound").unwrap();
    assert!(AudioDecoder::open(&path).is_err());
}

/// The demuxers that read a file by probing its content, claiming no extension of it, by the
/// extensions they read.
const PROBING_DEMUXERS: &[(&str, &str)] = &[
    ("wav", "wav"),
    ("aif", "aiff"),
    ("aiff", "aiff"),
    ("oga", "ogg"),
    ("opus", "ogg"),
];

/// The FFmpeg we build enables its demuxers one by one (`build-ffmpeg.sh`): an extension the file
/// picker offers with no demuxer reading it is a file picked that never plays.
#[test]
fn every_audio_file_extension_has_a_demuxer() {
    let demuxers = crate::demuxers();
    let names: Vec<&str> = demuxers.iter().map(|(name, _)| name.as_str()).collect();
    let unread: Vec<_> = (AUDIO_FILE_EXTENSIONS.iter())
        .filter(|extension| {
            let claimed = (demuxers.iter())
                .flat_map(|(_, extensions)| extensions)
                .any(|claimed| claimed.eq_ignore_ascii_case(extension));
            let probed = (PROBING_DEMUXERS.iter())
                .any(|(probed, demuxer)| probed == *extension && names.contains(demuxer));
            !claimed && !probed
        })
        .collect();
    assert!(
        unread.is_empty(),
        "no demuxer reads {unread:?}; the demuxers are {demuxers:?}"
    );
}

/// A time falls on the nearest sample, before the file's start too.
#[test]
fn a_time_falls_on_the_nearest_sample() {
    assert_eq!(decoded_sample_at(1_000_000_000), 48_000);
    assert_eq!(decoded_sample_at(10_417), 1, "rounded");
    assert_eq!(decoded_sample_at(-1_000_000_000), -48_000);
}
