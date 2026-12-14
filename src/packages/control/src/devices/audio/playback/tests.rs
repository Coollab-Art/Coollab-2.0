use super::read_ahead::Reader;
use super::shared::FRAMES_PER_SECOND;
use super::*;
use crate::devices::test_support::{run_due, tasks};
use media::{AudioDecoder, DecodedAudio, test_audio_file};

const HISTORY: Duration = Duration::from_millis(100);

/// The nanoseconds of the timeline's frame `frame`.
fn time_of(frame: i64) -> i64 {
    (frame as f64 * 1e9 / FRAMES_PER_SECOND).round() as i64
}

/// A playback's shared state reading `ending`, filled around `time_in_nanoseconds` as the
/// read-ahead does.
fn filled_at(ending: AudioEnding, times_in_nanoseconds: &[i64]) -> PlaybackShared {
    let shared = PlaybackShared::new();
    shared.set_history(HISTORY);
    shared.set_ending(ending);
    let writer = lock(&shared.ring).writer();
    let mut reader = Reader::new(AudioDecoder::open(&test_audio_file()).unwrap(), writer);
    for &time in times_in_nanoseconds {
        shared.seek(time);
        reader.fill(&shared).unwrap();
    }
    shared
}

fn assert_same(actual: &[f32], expected: &[f32]) {
    assert_eq!(actual.len(), expected.len());
    for (index, (actual, expected)) in actual.iter().zip(expected).enumerate() {
        assert!(
            (actual - expected).abs() < 1e-3,
            "sample {index}: {actual} is not {expected}"
        );
    }
}

/// The window the analysis reads around the position is the file's, as the tests app hears it
/// whole; after a jump, forward or back, the read-ahead decodes from there.
#[test]
fn the_ring_holds_the_file_around_the_position() {
    let whole = DecodedAudio::decode(&test_audio_file()).unwrap();
    let times = [1_000_000_000, 3_000_000_000, 500_000_000];
    for (index, &time) in times.iter().enumerate() {
        let shared = filled_at(AudioEnding::Loop, &times[..=index]);
        let (heard, decoded) = shared.snapshot(time, HISTORY);
        assert!(decoded);
        let expected = whole.window_ending_at(time, HISTORY);
        for (heard, expected) in heard.channels.iter().zip(&expected) {
            assert_same(heard, expected);
        }
    }
}

/// Looping, the window spanning the wrap reads the file's end, then its start.
#[test]
fn a_loop_reads_across_its_wrap() {
    let whole = DecodedAudio::decode(&test_audio_file()).unwrap();
    let length = whole.channels[0].len() as i64;
    let after_the_wrap = 2400;
    let time = time_of(length + after_the_wrap);
    let shared = filled_at(AudioEnding::Loop, &[time]);
    let [left, _] = shared.snapshot(time, HISTORY).0.channels;
    let count = left.len();
    let (end, start) = left.split_at(count - after_the_wrap as usize);
    assert_same(
        end,
        &whole.channels[0][whole.channels[0].len() - end.len()..],
    );
    assert_same(start, &whole.channels[0][..after_the_wrap as usize]);
}

/// Past the end with the Silence ending, and before the start, silence.
#[test]
fn past_the_end_and_before_the_start_is_silence() {
    let whole = DecodedAudio::decode(&test_audio_file()).unwrap();
    let length = whole.channels[0].len() as i64;
    let past = time_of(length) + 1_000_000_000;
    let shared = filled_at(AudioEnding::Silence, &[past]);
    let [left, right] = shared.snapshot(past, HISTORY).0.channels;
    assert!(left.iter().chain(&right).all(|sample| *sample == 0.0));

    let shared = filled_at(AudioEnding::Silence, &[50_000_000]);
    let [left, _] = shared.snapshot(50_000_000, HISTORY).0.channels;
    let (before, after) = left.split_at(left.len() / 2);
    assert!(before.iter().all(|sample| *sample == 0.0));
    assert_same(after, &whole.channels[0][..after.len()]);
}

fn playback() -> AudioPlayback {
    AudioPlayback::stand_in(Arc::new(|| {}))
}

fn the_test_file() -> AudioFile {
    AudioFile {
        path: test_audio_file(),
        revision: 0,
    }
}

/// The output device is open only while a file plays, and opened again once lost.
#[test]
fn the_output_is_open_while_a_file_is_set() {
    let (tasks, now) = tasks();
    let mut playback = playback();
    run_due(&tasks);
    assert_eq!(playback.output_device_name(), None);

    playback.set_file(&tasks, Some(&the_test_file()));
    run_due(&tasks);
    assert_eq!(
        playback.output_device_name().as_deref(),
        Some("Test output")
    );
    assert_eq!(playback.file_duration(), Some(Duration::from_secs(4)));

    playback.set_stand_in_output_plugged(false);
    *lock(&now) += DEVICE_CHECK_INTERVAL;
    run_due(&tasks);
    assert!(playback.output_problem().is_some());
    assert_eq!(playback.output_device_name(), None);
    assert_eq!(playback.heard_time_in_nanoseconds(Instant::now()), None);

    playback.set_stand_in_output_plugged(true);
    *lock(&now) += DEVICE_CHECK_INTERVAL;
    run_due(&tasks);
    assert!(playback.output_problem().is_none());
    assert_eq!(
        playback.output_device_name().as_deref(),
        Some("Test output")
    );

    playback.set_file(&tasks, None);
    run_due(&tasks);
    assert_eq!(playback.output_device_name(), None);
}

/// No output device: a status saying so, with what to do.
#[test]
fn a_missing_output_is_a_problem() {
    let (tasks, _now) = tasks();
    let mut playback = playback();
    playback.set_stand_in_output_plugged(false);
    playback.set_file(&tasks, Some(&the_test_file()));
    run_due(&tasks);
    let problem = playback.output_problem().unwrap();
    assert!(!problem.fixes().is_empty());
}

/// Playing, the device moves the time heard by what it played, at the speed times the file's
/// rate over its own; paused, it holds.
#[test]
fn the_time_heard_follows_what_the_device_played() {
    let (tasks, _now) = tasks();
    let mut playback = playback();
    playback.set_file(&tasks, Some(&the_test_file()));
    run_due(&tasks);
    playback.drive(true, 2.0, HISTORY);
    playback.seek(1_000_000_000);
    playback.advance_stand_in_output(44_100);
    let heard = playback.heard_time_in_nanoseconds(Instant::now()).unwrap();
    assert_eq!(heard, 3_000_000_000, "a second of the device at 2x");

    playback.drive(false, 2.0, HISTORY);
    playback.advance_stand_in_output(44_100);
    assert_eq!(playback.heard_time_in_nanoseconds(Instant::now()), None);
    playback.drive(true, 2.0, HISTORY);
    assert_eq!(
        playback.heard_time_in_nanoseconds(Instant::now()),
        Some(heard)
    );
}

/// Another ending lays the file anew past where it plays, without opening it again.
#[test]
fn another_ending_keeps_the_file_open() {
    let whole = DecodedAudio::decode(&test_audio_file()).unwrap();
    let length = whole.channels[0].len() as i64;
    let past = time_of(length) + 1_000_000_000;
    let shared = filled_at(AudioEnding::Loop, &[past]);
    let writer = lock(&shared.ring).writer();
    let mut reader = Reader::new(AudioDecoder::open(&test_audio_file()).unwrap(), writer);
    top_up(&mut reader, &shared);
    let [looped, _] = shared.snapshot(past, HISTORY).0.channels;
    assert!(looped.iter().any(|sample| *sample != 0.0));

    shared.set_ending(AudioEnding::Silence);
    assert!(reader.needs_filling(&shared));
    top_up(&mut reader, &shared);
    let (silent, decoded) = shared.snapshot(past, HISTORY);
    assert!(decoded);
    assert!(
        silent
            .channels
            .iter()
            .flatten()
            .all(|sample| *sample == 0.0)
    );
}

/// Fills the ring as the read-ahead does, round after round, until it needs nothing more.
fn top_up(reader: &mut Reader, shared: &PlaybackShared) {
    for _ in 0..10 {
        if !reader.needs_filling(shared) {
            return;
        }
        reader.fill(shared).unwrap();
    }
    panic!("the ring is never topped up");
}
