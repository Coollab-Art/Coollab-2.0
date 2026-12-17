//! A test binary of its own: call-site interest is process-wide, so another
//! test's recording, on another thread, would enable the call sites this one
//! measures disabled.

use profiler::{ScopeRecorder, Trace};
use std::time::{Duration, Instant};
use tracing_subscriber::layer::SubscriberExt;

/// The instrumentation ships in release builds, always installed: off, a
/// scope must cost next to nothing. Generous bound, for a debug build on a
/// busy CI machine; it is a few nanoseconds in practice.
#[test]
fn a_scope_costs_next_to_nothing_while_nothing_records() {
    let recorder = ScopeRecorder::new();
    let subscriber = tracing_subscriber::registry().with(recorder.layer());
    tracing::subscriber::with_default(subscriber, || {
        // Off again after a recording: its end must disable the call sites
        // its start enabled.
        drop(recorder.start(Trace::Skip));
        let started = Instant::now();
        for index in 0..100_000_u64 {
            let _scope = tracing::info_span!("off", kind = "Test", task = index).entered();
        }
        let per_scope = started.elapsed() / 100_000;
        assert!(
            per_scope < Duration::from_nanos(200),
            "{per_scope:?} per scope"
        );

        // A flight recording of another thread, always on in the editor, costs this one's scopes
        // a check of the thread each, never a span made: about 240 ns in an optimized build and
        // 2.4 microseconds in a debug one, both measured on 2026-12-17 on an i5-9300HF.
        let _flight = std::thread::scope(|scope| {
            scope
                .spawn(|| recorder.start_flight(Duration::from_secs(1)))
                .join()
                .unwrap()
        });
        let started = Instant::now();
        for index in 0..100_000_u64 {
            let _scope = tracing::info_span!("elsewhere", kind = "Test", task = index).entered();
        }
        let per_scope = started.elapsed() / 100_000;
        assert!(
            per_scope < Duration::from_micros(10),
            "{per_scope:?} per scope, another thread flying"
        );
    });
}
