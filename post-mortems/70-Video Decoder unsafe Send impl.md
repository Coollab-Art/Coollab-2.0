# Video Decoder Send Impl

*2026 May 8*

Followup to [66-Video Playback Node.md](66-Video%20Playback%20Node.md). A code review flagged the two `unsafe impl Send/Sync for RtnVideoPlayer` lines as violating CLAUDE.md's "no `unsafe` for library workarounds" rule. We reevaluated and narrowed the surface instead of removing it.

## Decision

~~Push `unsafe impl Send` down onto `VideoDecoder` (the inner struct that holds the ffmpeg pointers).~~ The `unsafe impl Send` now sits on `OpenedVideo`, the decoder with its buffer of decoded frames, which the jobs decoding it move between the pool's workers (`348-Video Decoding as Jobs.md`). Delete both `unsafe impl Send` and `unsafe impl Sync` on `RtnVideoPlayer`. With `VideoDecoder: Send`, the `Mutex<Option<VideoDecoder>>` field gives us `Send + Sync` for free (`Mutex<T>: Send + Sync` whenever `T: Send`), so `RtnVideoPlayer` becomes auto-`Send + Sync`.

Net: one `unsafe` line instead of two, sitting on the type whose invariants it actually describes.

## Rejected alternatives

- **Move the decoder to its own owned thread with channel-based access** - eliminates `unsafe` entirely. ~~Rejected for now: adds thread/channel overhead and at least one frame of latency for a runtime that's currently single-threaded. Per-frame decode for typical codecs (H.264 1080p) is a few ms, not a bottleneck. Kept as a future-work note in [[Video]] in case we hit perf walls on 4K HEVC or scrubbing.~~ Re-decided when decoding moved off the UI thread: it runs as jobs on the shared pool rather than on a thread of its own, keeping this `unsafe` (`348-Video Decoding as Jobs.md`).
- **Keep both `unsafe impl Send` and `unsafe impl Sync` on `RtnVideoPlayer`** (status quo). Rejected: the `Sync` impl is redundant - `Mutex` already provides it. Asserting it ourselves obscures that, and puts the unsafe far from the type that owns the raw pointers.

## Why the unsafe is sound

~~`RuntimeNode: Send + Sync` is genuinely exercised - `Runtime` is moved to the render thread via `Arc<Mutex<Runtime>>` + `std::thread::spawn` in `render_loop.rs`.~~ The jobs decoding a video run on the pool's workers, so the decoder genuinely moves between threads. The ffmpeg types (`Input`, `decoder::Video`, `scaling::Context`) wrap raw C pointers and are not auto-`Send`, but ffmpeg's C API permits moving them across threads as long as no two threads use the same instance concurrently. ~~The wrapping `Mutex<Option<VideoDecoder>>` in `RtnVideoPlayer` enforces that.~~ The call's `Arc<Mutex<VideoStream>>` holding the `OpenedVideo` enforces that: the frame job and the read-ahead job reach it only through that mutex.
