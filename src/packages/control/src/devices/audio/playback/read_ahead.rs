//! Decoding the file ahead of the played position, into the ring the output plays and the
//! analysis reads: a task looping on `task.sleep`, its decoding in blocking slices.

use super::shared::{FRAMES_PER_SECOND, PlaybackShared, loop_start_and_file_frame};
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
    /// Who writes its frames into the ring (`TimelineRing::writer`).
    pub writer: u64,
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
        let mut reader = Reader::new(decoder, self.writer);
        loop {
            // Asked on the task's own thread: idle, the read-ahead hands no slice to a blocking
            // worker.
            if !reader.needs_filling(&self.shared) {
                task.sleep(READ_AHEAD_INTERVAL).await;
                continue;
            }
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
    /// Who it writes into the ring as (`TimelineRing::writer`).
    writer: u64,
    /// What plays past the file's end, as of the last fill: another one lays the timeline anew.
    ending: Option<AudioEnding>,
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
    pub(super) fn new(decoder: AudioDecoder, writer: u64) -> Self {
        let length = decoder
            .duration()
            .map(|duration| audio_sample_count(duration, FRAMES_PER_SECOND) as i64);
        Self {
            decoder,
            writer,
            ending: None,
            length,
            loop_start: 0,
            next: None,
            decoded_until: None,
            decoding_from_the_start: false,
            ended: false,
            empty_ends: 0,
        }
    }

    /// Whether [`Self::fill`] has something to do: the ring to grow, to lay anew, or to top up.
    /// Cheap: no decoding, the ring's lock held only to read where it is.
    pub(super) fn needs_filling(&self, shared: &PlaybackShared) -> bool {
        let wanted = Wanted::of(shared);
        let ring = lock(&shared.ring);
        let (start, end) = ring.held();
        ring.capacity() < wanted.capacity
            || self.ending != Some(shared.ending())
            || self.must_seek(wanted.cursor, start, end)
            || self.next.is_some_and(|next| next < wanted.end)
    }

    /// Tops the ring up to [`READ_AHEAD`] past the position - at the speed it plays -, holding
    /// the history its readers read behind it; decodes from a seek first when the position is not
    /// in what the ring holds, the ring is not what it wrote, or the file's ending changed. Slow:
    /// decodes.
    pub(super) fn fill(&mut self, shared: &PlaybackShared) -> Result<()> {
        utils::debug_assert_off_ui_thread("decoding an audio file");
        let wanted = Wanted::of(shared);
        grow(shared, wanted.capacity);
        let ending = shared.ending();
        let (start, end) = lock(&shared.ring).held();
        if self.ending != Some(ending) || self.must_seek(wanted.cursor, start, end) {
            self.ending = Some(ending);
            self.seek(wanted.cursor - wanted.behind, ending)?;
        }
        // Bounded, so a ring that never gets there hands the blocking worker back.
        let mut written = 0;
        while let Some(next) = self.next
            && next < wanted.end
            && written <= 2 * wanted.ahead
        {
            written += self.write_next(shared, next)?;
        }
        Ok(())
    }

    /// Whether the position, at `cursor`, is outside what the ring holds, `[start, end)`, or the
    /// ring is not what this reader wrote.
    fn must_seek(&self, cursor: i64, start: i64, end: i64) -> bool {
        self.next != Some(end) || cursor < start || cursor > end
    }

    /// Puts the decoder where the timeline's frame `from` plays, the next write there.
    fn seek(&mut self, from: i64, ending: AudioEnding) -> Result<()> {
        let (loop_start, frame) = loop_start_and_file_frame(from, ending, self.length);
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
            lock(&shared.ring).write_silence(self.writer, next, count as usize);
            self.next = Some(next + count);
            return Ok(count);
        }
        let Some(chunk) = self.decoder.next_chunk()? else {
            self.reached_the_end()?;
            return Ok(0);
        };
        let first = self.loop_start + chunk.first_sample;
        let length = chunk.channels.first().map_or(0, Vec::len) as i64;
        lock(&shared.ring).write(self.writer, first, &chunk.channels);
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
        match (self.ending.unwrap_or_default(), length) {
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

/// Where the ring should be, around the position: as frames of the timeline.
struct Wanted {
    /// The frame the output plays next.
    cursor: i64,
    /// Kept behind the cursor.
    behind: i64,
    /// Decoded ahead of the cursor.
    ahead: i64,
    /// The frame the ring should reach.
    end: i64,
    /// What the ring should hold.
    capacity: usize,
}

impl Wanted {
    fn of(shared: &PlaybackShared) -> Self {
        let cursor = shared.position().floor() as i64;
        let behind = audio_sample_count(shared.history() + BEHIND_MARGIN, FRAMES_PER_SECOND) as i64;
        let ahead =
            (READ_AHEAD.as_secs_f64() * shared.speed().max(1.0) * FRAMES_PER_SECOND).ceil() as i64;
        Self {
            cursor,
            behind,
            ahead,
            end: cursor + ahead,
            capacity: (behind + 2 * ahead) as usize,
        }
    }
}

/// Grows the ring to hold `capacity` frames: the longer ring allocated outside its lock, which
/// the output's callback takes, and the shorter freed outside it, the lock held only to copy the
/// frames over.
fn grow(shared: &PlaybackShared, capacity: usize) {
    if lock(&shared.ring).capacity() >= capacity {
        return;
    }
    let mut grown = TimelineRing::new(capacity);
    {
        let mut ring = lock(&shared.ring);
        ring.copy_into(&mut grown);
        std::mem::swap(&mut *ring, &mut grown);
    }
    drop(grown);
}
