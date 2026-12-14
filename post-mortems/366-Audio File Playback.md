# Audio File Playback

*2026 December 14*

Steps 1 and 4 of the audio overhaul. The project's audio source (`AudioSource`, in the document's `audio` root map) is the live input or a file of the project, which is heard on the default output device and gives the audio role (`364-Audio Role and Devices.md`) the window ending at the preview's time, so what scenes react to is what is heard. FFmpeg decodes it (`media::AudioDecoder`, at a fixed 48 kHz through swresample, built into our FFmpeg release for this); `control::AudioPlayback` plays it. Decided with the user on 2026-12-13.

## Alternatives considered

**The clock follows the played position while a file plays, vs the playback following the clock.** Each frame, `LiveClock::next_following` takes the time from what the output stream played (its reported latency subtracted), so picture and sound cannot drift apart. A hitch makes the picture jump ahead instead of slowing time, as the wall clock's 50 ms cap does (fixed-rate calls drop the ticks over their cap, as when time flies), and a time heard behind the clock holds it rather than moving it back. The wall clock drives it otherwise: the live input, paused, or no output device, the file then still feeding the role at the wall clock's time, silently.

**Varispeed at a speed other than 1.** The stream reads the file at the preview's speed, resampled by that ratio, so the pitch follows the speed, as on a turntable, and the picture stays in sync at any speed.

**A cpal output stream resampling by cubic interpolation, vs rodio, vs rubato.** cpal is already the input's crate (WASAPI, CoreAudio, ALSA), so the output adds no dependency. rodio would bring decoders, a mixer and a sink we would bypass, and hides the sample-accurate played position the clock reads and a ratio changing per callback. The callback reads the decoded ring at a fractional position advancing by `speed * 48 kHz / device rate` - almost never 1, a device often running at 44.1 kHz - by cubic interpolation: allocation-free, following a speed change at the next callback, and unit-tested without a device. `rubato` (a sinc resampler with a changing ratio) only if the quality is heard lacking.

**The file decoded ahead as it plays, vs decoded whole.** A whole song in f32 at 48 kHz stereo is about 23 MB a minute. A task decodes ahead of the played position into a ring laid on the clock's timeline, each chunk placed by its first sample, so a seek's first chunk lands where it belongs, keeping the last window behind the position for the analysis. `media::DecodedAudio` (whole-file) stays for the tests app's short WAV.

**A loop's length taken only from a decode from the file's start.** `AudioDecoder::seek` restarts the resampler at the packet it lands on, so a decode started mid-file can end a frame off one from the start, and every loop then landed one frame early: a flaky test caught it as an exact one-frame shift. The read-ahead keeps a length found after a seek only until a decode from the start gives one.

**The playback moved to the clock once per frame, vs each preview command forwarding its seek.** The plan had the preview commands (seek, restart, play) forward their move to the playback. The clock is moved from more places than commands - the seek command, a restart of the preview, a project opening on its saved time - so the playback reads `LiveClock::take_moved_to` once per frame instead, and no path that moves the clock can forget to move the sound.

**The `audio` root map bumps the document format, although an older build reads past it.** An older build ignores an unknown root map when it projects the document, but its unused-assets cleanup would then list the song's asset as unused, ticked by default, and the user could delete their song. The format note 9 says so (`project/folder.rs`).

**The file is the project's source only, not a scene.** No Audio File scene format, so no per-scene override by a file (the user's scope for now, `Audio.md`): when it comes, the history its readers need reaches it as a bake's region does, and hearing it beside the root source needs a mixer.
