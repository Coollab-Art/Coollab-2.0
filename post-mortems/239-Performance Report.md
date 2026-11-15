# Performance Report

*2026 November 15*

A user could tell us a project was slow, but not show us. Now Help > "Record a performance report..." records for up to 30 seconds while they reproduce it, every timing scope kept with its trace; stopping bundles that with the editor's always-on measures - its frames, its tasks, the preview's costs, the runtime's counters and resources, the system, the debug options on - into one JSON, and opens a bug report that carries it (`performance_report.rs`). A watchdog thread logs a frame that never ends (`freeze_watchdog.rs`). Stage H of the profiling plan.

## Alternatives considered

**A JSON bundle riding with a bug report, vs a file of its own to send.** The feedback pipeline already has the consent dialog, the endpoint, the redaction of the user's home folder and the .zip of an unsent report. The bundle is one more part of a bug report, ticked by default when the user recorded one, gzipped as the log is, stored beside it on the endpoint (`performance.json.gz`), and in the .zip as `performance.json`.

**The trace dropped past a size, vs a shorter recording or a cut trace.** A trace of a few seconds in a debug build is megabytes; 30 seconds is tens. The statistics say what is slow, the trace only shows it in time, so a bundle whose gzip passes its budget is rebuilt without its trace rather than recording less.

**The endpoint raised to 25 MB, vs a report this small or an upload of its own.** At 5 MB, the bundle had 512 KB beside the log: about three seconds of a debug build's trace. Raising the limit costs nothing but what a flood could store - at the daily cap of 300 reports, at most 7.5 GB a day, which the bucket's two-month lifecycle deletes - and a second upload request would have added code on both sides for the same result. The bundle gets 14 MB compressed, the log keeps 3 MB, and the team's Discord channel hears when a day passes 50 reports and when it reaches the cap, so a flood is cleaned up before it costs anything.

**One timestamp anchor, vs every timestamp in the log's format.** The trace's times are microseconds from the recording's start, as the Chrome trace format has them, and the bundle's `recording_started_at` writes that start as the log's lines write their time: one grep lines them up. Rewriting every trace event would make the file unreadable by the tools that open a trace.

**The watchdog logs, vs a marker of its own beside the crash markers.** A frame stuck long enough for the user to kill the app leaves the session's `.running` marker unlocked, which the next launch already offers like a crash, with that session's log. The watchdog's job is only to put the freeze in that log: the phase the frame was stuck in, and how long it lasted if it ends. A frame that ends is already reported by the frame times' freeze detection (`238-Editor Frame Times and Bench.md`). It watches only frames under way: an idle editor waits for input between frames, which is no freeze. Test editors don't start it: a test steps its frames by hand. It writes through the log's background writer like any line, never flushing it itself: the writer's only flush stops it for good, which the first version did, losing every line after the first stuck frame.
