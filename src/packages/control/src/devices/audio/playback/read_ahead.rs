//! Decoding the file ahead of the played position, into the ring the output plays and the
//! analysis reads: a task looping on `task.sleep`, its decoding in blocking slices.

use super::shared::{FRAMES_PER_SECOND, PlaybackShared, file_frame};
use super::timeline_ring::TimelineRing;
use super::{AudioEnding, AudioFile, FileStatus};
use derivative::Derivative;
use media::AudioDecoder;
use slots::audio_sample_count;
use std::sync::Arc;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::{Result, lock};

/// How much real time of the file is decoded ahead of the position: what a hitch of the
/// read-ahead's thread may last before the output plays silence.
const READ_AHEAD: Duration = Duration::from_millis(500);

/// How often the read-ahead tops the ring up.
const READ_AHEAD_INTERVAL: Duration = Duration::from_millis(20);

/// Kept behind the position beyond what its readers read: the output's latency and the time since
/// its last callback, which the time heard - the clock's - lags the position by.
const BEHIND_MARGIN: Duration = Duration::from_millis(500);

/// How often a file that failed to open is tried again: it may be on its way into the project.
const OPEN_RETRY_INTERVAL: Duration = Duration::from_secs(1);

/// The frames of silence written at once, before the file's start or past its end.
const SILENCE_CHUNK: usize = 4096;

/// Opens the file, then keeps the ring holding what is around the position: the last history of
/// it behind, [`READ_AHEAD`] ahead, decoded from a seek when the position moved away.
#[derive(Derivative)]
#[derivative(Debug)]
pub(super) struct ReadAudioAhead {
    pub file: AudioFile,
    #[derivative(Debug = "ignore")]
    pub shared: Arc<PlaybackShared>,
    #[derivative(Debug = "ignore")]
    pub status: Arc<FileStatus>,
}

impl Task for ReadAudioAhead {
    type Output = ();

    fn name(&self) -> String {
        "Read the audio file ahead".into()
    }

    fn family(&self) -> Family {
        Family::Background
    }

    /// The body only awaits its slices.
    fn lane(&self) -> Lane {
        Lane::Cpu
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    /// Wanted by the playback holding its handle.
    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Cancel
    }

    fn visibility(&self) -> Visibility {
        Visibility::Invisible
    }

    /// Keeps running during a performance: the song plays on.
    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Refused {
            why: "It decodes the project's audio file: cancelled, the song would stop".into(),
        }
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        let decoder = loop {
            let path = self.file.path.clone();
            match task.blocking(move || AudioDecoder::open(&path)).await? {
                Ok(decoder) => break decoder,
                Err(error) => {
                    self.status.publish(Err(error.context(format!(
                        "could not play the audio file '{}'",
                        utils::display_filename(&self.file.path)
                    ))));
                    task.sleep(OPEN_RETRY_INTERVAL).await;
                }
            }
        };
        let duration = decoder.duration();
        self.status.publish(Ok(duration));
        let mut reader = Reader::new(decoder, self.file.ending);
        loop {
            let shared = self.shared.clone();
            let filled;
            (reader, filled) = task
                .blocking(move || {
                    let filled = reader.fill(&shared);
                    (reader, filled)
                })
                .await?;
            // A packet the decoder refuses is skipped, the problem shown until one decodes again.
            self.status.publish(
                filled
                    .map(|()| duration)
                    .map_err(|error| error.context("could not decode the audio file")),
            );
            task.sleep(READ_AHEAD_INTERVAL).await;
        }
    }
}

/// The decoder, and where what it decodes next lands on the timeline.
pub(super) struct Reader {
    decoder: AudioDecoder,
    ending: AudioEnding,
    /// How many frames the file holds: from its duration at first, from where its decoding ended
    /// once it did.
    length: Option<i64>,
    /// Where on the timeline the loop being decoded starts: the file's frame 0 there.
    loop_start: i64,
    /// The timeline's frame the next write lands on: `None` until the first seek.
    next: Option<i64>,
    /// The file's frame after the last decoded since the last seek: where it ends, once it does.
    decoded_until: Option<i64>,
    /// Whether the decoding since the last seek started at the file's start. One started midway
    /// restarts the resampler there, and can end a frame off, which every loop would add up.
    decoding_from_the_start: bool,
    /// Whether the file ended with no loop after: silence from there on.
    ended: bool,
    /// The ends of the file met in a row with nothing decoded between: a file holding nothing
    /// ends, rather than loops forever.
    empty_ends: u32,
}

impl Reader {
    pub(super) fn new(decoder: AudioDecoder, ending: AudioEnding) -> Self {
        let length = decoder
            .duration()
            .map(|duration| audio_sample_count(duration, FRAMES_PER_SECOND) as i64);
        Self {
            decoder,
            ending,
            length,
            loop_start: 0,
            next: None,
            decoded_until: None,
            decoding_from_the_start: false,
            ended: false,
            empty_ends: 0,
        }
    }

    /// Tops the ring up to [`READ_AHEAD`] past the position - at the speed it plays -, holding
    /// the history its readers read behind it; decodes from a seek first when the position is not
    /// in what the ring holds, or the ring is not what it wrote. Slow: decodes.
    pub(super) fn fill(&mut self, shared: &PlaybackShared) -> Result<()> {
        utils::debug_assert_off_ui_thread("decoding an audio file");
        let cursor = shared.position().floor() as i64;
        let behind = audio_sample_count(shared.history() + BEHIND_MARGIN, FRAMES_PER_SECOND) as i64;
        let ahead =
            (READ_AHEAD.as_secs_f64() * shared.speed().max(1.0) * FRAMES_PER_SECOND).ceil() as i64;
        grow(shared, (behind + 2 * ahead) as usize);
        let (start, end) = lock(&shared.ring).held();
        if self.next != Some(end) || cursor < start || cursor > end {
            self.seek(cursor - behind)?;
        }
        let wanted_end = cursor + ahead;
        // Bounded, so a ring that never gets there hands the blocking worker back.
        let mut written = 0;
        while let Some(next) = self.next
            && next < wanted_end
            && written <= 2 * ahead
        {
            written += self.write_next(shared, next)?;
        }
        Ok(())
    }

    /// Puts the decoder where the timeline's frame `from` plays, the next write there.
    fn seek(&mut self, from: i64) -> Result<()> {
        let (loop_start, frame) = file_frame(from, self.ending, self.length);
        // Before the file's start, it is decoded from its start, silence written up to there.
        self.decoder.seek(Duration::from_secs_f64(
            frame.max(0) as f64 / FRAMES_PER_SECOND,
        ))?;
        self.loop_start = loop_start;
        self.next = Some(from);
        self.decoded_until = None;
        self.decoding_from_the_start = frame <= 0;
        self.ended = false;
        self.empty_ends = 0;
        Ok(())
    }

    /// Writes what plays from the timeline's frame `next`: silence before the file's start or
    /// past its end, else its next chunk. At the end of the file, nothing: a loop starts again
    /// from its start. Returns how many frames it wrote.
    fn write_next(&mut self, shared: &PlaybackShared, next: i64) -> Result<i64> {
        let before_start = self.loop_start - next;
        if before_start > 0 || self.ended {
            let count = if self.ended {
                SILENCE_CHUNK as i64
            } else {
                before_start.min(SILENCE_CHUNK as i64)
            };
            lock(&shared.ring).write_silence(next, count as usize);
            self.next = Some(next + count);
            return Ok(count);
        }
        let Some(chunk) = self.decoder.next_chunk()? else {
            self.reached_the_end()?;
            return Ok(0);
        };
        let first = self.loop_start + chunk.first_sample;
        let length = chunk.channels.first().map_or(0, Vec::len) as i64;
        lock(&shared.ring).write(first, &chunk.channels);
        self.next = Some(first + length);
        self.decoded_until = Some(chunk.first_sample + length);
        self.empty_ends = 0;
        Ok(length)
    }

    /// At the end of the file: its length now known, looped from its start, or ended.
    fn reached_the_end(&mut self) -> Result<()> {
        if let Some(decoded_until) = self.decoded_until
            && (self.decoding_from_the_start || self.length.is_none())
        {
            self.length = Some(decoded_until);
        }
        self.empty_ends += 1;
        let length = self.length.filter(|length| *length > 0);
        match (self.ending, length) {
            (AudioEnding::Loop, Some(length)) if self.empty_ends < 2 => {
                self.decoder.seek(Duration::ZERO)?;
                self.loop_start += length;
                self.next = Some(self.loop_start);
                self.decoded_until = None;
                self.decoding_from_the_start = true;
            }
            (AudioEnding::Loop | AudioEnding::Silence, _) => self.ended = true,
        }
        Ok(())
    }
}

/// Grows the ring to hold `capacity` frames, allocating outside its lock.
fn grow(shared: &PlaybackShared, capacity: usize) {
    if lock(&shared.ring).capacity() >= capacity {
        return;
    }
    let grown = TimelineRing::new(capacity);
    lock(&shared.ring).grow_into(grown);
}
