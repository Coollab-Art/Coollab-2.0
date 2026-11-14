//! Timing scopes are `tracing` spans. While recording, the [`ScopeRecorder`]
//! layer times each span between its enters and exits, and keeps statistics
//! per scope and thread, and optionally a trace; while not recording, its
//! filter disables every span's call site, so a scope costs about a
//! nanosecond. See `232-Timing Scopes.md`.

use serde::Serialize;
use serde_json::{Value, json};
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing::field::{Field, Visit};
use tracing::subscriber::Interest;
use tracing::{Metadata, Subscriber, span};
use tracing_subscriber::layer::{Context, Filter, Layer};
use tracing_subscriber::registry::LookupSpan;
use utils::{DurationHistogram, lock};
use web_time::Instant;

/// A trace stops growing past this many slices, so a recording left on
/// can't take all the memory.
const MAX_TRACE_SLICES: usize = 1_000_000;

/// Records timing scopes on demand. Clones share one recording: install
/// [`Self::layer`] once, and start and stop from anywhere.
#[derive(Clone, Default)]
pub struct ScopeRecorder {
    shared: Arc<Shared>,
}

#[derive(Default)]
struct Shared {
    recording: AtomicBool,
    recording_state: Mutex<Option<Recording>>,
}

struct Recording {
    started_at: Instant,
    /// By scope, then thread.
    statistics: HashMap<(String, String), DurationHistogram>,
    trace: Option<Trace>,
}

#[derive(Clone, Debug, Default)]
struct Trace {
    slices: Vec<TraceSlice>,
    thread_names: BTreeMap<u64, String>,
    truncated: bool,
}

/// One stretch of a span between an enter and its exit.
#[derive(Clone, Debug)]
struct TraceSlice {
    scope: String,
    fields: String,
    task: Option<u64>,
    thread: u64,
    start_in_microseconds: f64,
    duration_in_microseconds: f64,
}

/// What a recording measured.
#[derive(Clone, Debug, Serialize)]
pub struct ScopeReport {
    pub recorded_seconds: f64,
    /// The scopes that took the most time first.
    pub scopes: Vec<ScopeStatistics>,
    #[serde(skip)]
    trace: Option<Trace>,
}

/// One scope on one thread. Times are the span's own enters to exits,
/// the scopes nested in it included, and an async span's polls added up.
#[derive(Clone, Debug, Serialize)]
pub struct ScopeStatistics {
    /// The span's name, and its `kind` field after a colon when it has one:
    /// `execute: RenderPass`.
    pub scope: String,
    pub thread: String,
    pub count: u64,
    pub total_ms: f64,
    pub median_ms: f64,
    pub p95_ms: f64,
    pub max_ms: f64,
}

impl ScopeRecorder {
    pub fn new() -> Self {
        Self::default()
    }

    /// The layer to install on the global subscriber.
    pub fn layer<S>(&self) -> impl Layer<S> + use<S>
    where
        S: Subscriber + for<'a> LookupSpan<'a>,
    {
        RecorderLayer {
            shared: self.shared.clone(),
        }
        .with_filter(RecordingFilter {
            shared: self.shared.clone(),
        })
    }

    /// Starts a new recording, dropping one under way. `with_trace` also
    /// keeps every slice, for [`ScopeReport::chrome_trace`].
    pub fn start(&self, with_trace: bool) {
        *lock(&self.shared.recording_state) = Some(Recording {
            started_at: Instant::now(),
            statistics: HashMap::new(),
            trace: with_trace.then(Trace::default),
        });
        self.shared.recording.store(true, Ordering::Relaxed);
        tracing::callsite::rebuild_interest_cache();
    }

    /// Ends the recording, and what it measured; `None` when none was under
    /// way.
    pub fn stop(&self) -> Option<ScopeReport> {
        self.shared.recording.store(false, Ordering::Relaxed);
        tracing::callsite::rebuild_interest_cache();
        lock(&self.shared.recording_state)
            .take()
            .map(|recording| recording.report())
    }

    /// What the recording under way measured so far, without the trace.
    pub fn snapshot(&self) -> Option<ScopeReport> {
        lock(&self.shared.recording_state)
            .as_ref()
            .map(|recording| Recording {
                started_at: recording.started_at,
                statistics: recording.statistics.clone(),
                trace: None,
            })
            .map(|recording| recording.report())
    }

    pub fn is_recording(&self) -> bool {
        self.shared.recording.load(Ordering::Relaxed)
    }
}

impl Recording {
    fn report(self) -> ScopeReport {
        let milliseconds = |duration: Option<Duration>| {
            duration.map_or(0.0, |duration| duration.as_secs_f64() * 1000.0)
        };
        let mut scopes: Vec<ScopeStatistics> = self
            .statistics
            .into_iter()
            .map(|((scope, thread), histogram)| ScopeStatistics {
                scope,
                thread,
                count: histogram.count(),
                total_ms: milliseconds(Some(histogram.total())),
                median_ms: milliseconds(histogram.median()),
                p95_ms: milliseconds(histogram.quantile(0.95)),
                max_ms: milliseconds(Some(histogram.max())),
            })
            .collect();
        scopes.sort_by(|a, b| b.total_ms.total_cmp(&a.total_ms));
        ScopeReport {
            recorded_seconds: self.started_at.elapsed().as_secs_f64(),
            scopes,
            trace: self.trace,
        }
    }
}

impl ScopeReport {
    /// The recording's trace in the Chrome trace format, which
    /// ui.perfetto.dev opens: one slice per enter-exit of a span, and each
    /// task's slices chained as a flow, from thread to thread. `None` when the
    /// recording kept no trace.
    pub fn chrome_trace(&self) -> Option<String> {
        let trace = self.trace.as_ref()?;
        let mut events: Vec<Value> = trace
            .thread_names
            .iter()
            .map(|(thread, name)| {
                json!({"ph": "M", "name": "thread_name", "pid": 1, "tid": thread, "args": {"name": name}})
            })
            .collect();
        let mut by_task: BTreeMap<u64, Vec<&TraceSlice>> = BTreeMap::new();
        for slice in &trace.slices {
            events.push(json!({
                "ph": "X",
                "name": slice.scope,
                "pid": 1,
                "tid": slice.thread,
                "ts": slice.start_in_microseconds,
                "dur": slice.duration_in_microseconds,
                "args": {"fields": slice.fields},
            }));
            if let Some(task) = slice.task {
                by_task.entry(task).or_default().push(slice);
            }
        }
        for (task, mut slices) in by_task {
            if slices.len() < 2 {
                continue;
            }
            slices.sort_by(|a, b| a.start_in_microseconds.total_cmp(&b.start_in_microseconds));
            let last = slices.len() - 1;
            for (index, slice) in slices.iter().enumerate() {
                let phase = match index {
                    0 => "s",
                    index if index == last => "f",
                    _ => "t",
                };
                events.push(json!({
                    "ph": phase,
                    "bp": "e",
                    "name": "task",
                    "cat": "task",
                    "id": task,
                    "pid": 1,
                    "tid": slice.thread,
                    "ts": slice.start_in_microseconds,
                }));
            }
        }
        Some(json!({"traceEvents": events, "truncated": trace.truncated}).to_string())
    }
}

/// Disables every span's call site while nothing records, and every event
/// always: the layer only times spans.
struct RecordingFilter {
    shared: Arc<Shared>,
}

impl RecordingFilter {
    fn wants(&self, metadata: &Metadata<'_>) -> bool {
        metadata.is_span() && self.shared.recording.load(Ordering::Relaxed)
    }
}

impl<S> Filter<S> for RecordingFilter {
    fn enabled(&self, metadata: &Metadata<'_>, _context: &Context<'_, S>) -> bool {
        self.wants(metadata)
    }

    fn callsite_enabled(&self, metadata: &'static Metadata<'static>) -> Interest {
        if self.wants(metadata) {
            Interest::always()
        } else {
            Interest::never()
        }
    }
}

struct RecorderLayer {
    shared: Arc<Shared>,
}

/// What a span keeps while it lives, in its extensions.
struct SpanTiming {
    scope: String,
    fields: String,
    task: Option<u64>,
    busy: Duration,
    entered_at: Option<Instant>,
}

impl<S> Layer<S> for RecorderLayer
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_new_span(&self, attributes: &span::Attributes<'_>, id: &span::Id, context: Context<'_, S>) {
        let Some(span) = context.span(id) else {
            return;
        };
        let mut fields = SpanFields::default();
        attributes.record(&mut fields);
        let name = fields
            .function
            .unwrap_or_else(|| attributes.metadata().name().to_owned());
        let scope = match fields.kind {
            Some(kind) => format!("{name}: {kind}"),
            None => name,
        };
        span.extensions_mut().insert(SpanTiming {
            scope,
            fields: fields.others,
            task: fields.task,
            busy: Duration::ZERO,
            entered_at: None,
        });
    }

    fn on_enter(&self, id: &span::Id, context: Context<'_, S>) {
        if let Some(span) = context.span(id)
            && let Some(timing) = span.extensions_mut().get_mut::<SpanTiming>()
        {
            timing.entered_at = Some(Instant::now());
        }
    }

    fn on_exit(&self, id: &span::Id, context: Context<'_, S>) {
        let Some(span) = context.span(id) else {
            return;
        };
        let mut extensions = span.extensions_mut();
        let Some(timing) = extensions.get_mut::<SpanTiming>() else {
            return;
        };
        let Some(entered_at) = timing.entered_at.take() else {
            return;
        };
        let took = entered_at.elapsed();
        timing.busy += took;
        let mut recording = lock(&self.shared.recording_state);
        let Some(recording) = recording.as_mut() else {
            return;
        };
        let started_at = recording.started_at;
        let Some(trace) = recording.trace.as_mut() else {
            return;
        };
        if trace.slices.len() >= MAX_TRACE_SLICES {
            trace.truncated = true;
            return;
        }
        let (thread, thread_name) = current_thread();
        trace.thread_names.entry(thread).or_insert(thread_name);
        trace.slices.push(TraceSlice {
            scope: timing.scope.clone(),
            fields: timing.fields.clone(),
            task: timing.task,
            thread,
            start_in_microseconds: entered_at.saturating_duration_since(started_at).as_secs_f64()
                * 1e6,
            duration_in_microseconds: took.as_secs_f64() * 1e6,
        });
    }

    fn on_close(&self, id: span::Id, context: Context<'_, S>) {
        let Some(span) = context.span(&id) else {
            return;
        };
        let Some(timing) = span.extensions_mut().remove::<SpanTiming>() else {
            return;
        };
        if let Some(recording) = lock(&self.shared.recording_state).as_mut() {
            let (_, thread_name) = current_thread();
            recording
                .statistics
                .entry((timing.scope, thread_name))
                .or_default()
                .record(timing.busy);
        }
    }
}

/// A small id for the current thread, which the trace format wants as a
/// number, and its name.
fn current_thread() -> (u64, String) {
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    thread_local! {
        static ID: Cell<u64> = const { Cell::new(0) };
    }
    let id = ID.with(|id| {
        if id.get() == 0 {
            id.set(NEXT_ID.fetch_add(1, Ordering::Relaxed));
        }
        id.get()
    });
    let name = std::thread::current()
        .name()
        .map_or_else(|| format!("thread {id}"), str::to_owned);
    (id, name)
}

/// What the recorder reads off a span's fields: `kind` refines the scope,
/// `task` chains the trace's slices, `profiling`'s function scopes carry
/// the function's name as their message, and the rest goes to the trace.
#[derive(Default)]
struct SpanFields {
    kind: Option<String>,
    task: Option<u64>,
    function: Option<String>,
    others: String,
}

impl Visit for SpanFields {
    fn record_str(&mut self, field: &Field, value: &str) {
        match field.name() {
            "kind" => self.kind = Some(value.to_owned()),
            name => self.push_other(name, value),
        }
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        match field.name() {
            "task" => self.task = Some(value),
            name => self.push_other(name, value),
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        match field.name() {
            "message" => self.function = Some(format!("{value:?}")),
            "kind" => self.kind = Some(format!("{value:?}")),
            name => self.push_other(name, format_args!("{value:?}")),
        }
    }
}

impl SpanFields {
    fn push_other(&mut self, name: &str, value: impl std::fmt::Display) {
        if !self.others.is_empty() {
            self.others.push(' ');
        }
        let _ = write!(self.others, "{name}={value}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracing_subscriber::layer::SubscriberExt;

    fn with_recorder(recorder: &ScopeRecorder, work: impl FnOnce()) {
        let subscriber = tracing_subscriber::registry().with(recorder.layer());
        tracing::subscriber::with_default(subscriber, work);
    }

    fn statistics<'a>(report: &'a ScopeReport, scope: &str) -> &'a ScopeStatistics {
        report
            .scopes
            .iter()
            .find(|statistics| statistics.scope == scope)
            .unwrap_or_else(|| panic!("no {scope} in {:?}", report.scopes))
    }

    #[test]
    fn nothing_is_measured_outside_a_recording() {
        let recorder = ScopeRecorder::new();
        with_recorder(&recorder, || {
            let _scope = tracing::info_span!("before").entered();
        });
        assert!(recorder.stop().is_none());
    }

    /// The instrumentation ships in release builds, always installed: off,
    /// a scope must cost next to nothing. Generous bound, for a debug build
    /// on a busy CI machine; it is a few nanoseconds in practice.
    #[test]
    fn a_scope_costs_next_to_nothing_while_nothing_records() {
        let recorder = ScopeRecorder::new();
        with_recorder(&recorder, || {
            recorder.start(false);
            recorder.stop();
            let started = Instant::now();
            for index in 0..100_000_u64 {
                let _scope = tracing::info_span!("off", kind = "Test", task = index).entered();
            }
            let per_scope = started.elapsed() / 100_000;
            assert!(per_scope < Duration::from_nanos(200), "{per_scope:?} per scope");
        });
    }

    #[test]
    fn a_recording_counts_each_scope_and_kind() {
        let recorder = ScopeRecorder::new();
        with_recorder(&recorder, || {
            recorder.start(false);
            for _ in 0..3 {
                let _scope = tracing::info_span!("execute", kind = "RenderPass").entered();
            }
            let _scope = tracing::info_span!("execute", kind = "Blit").entered();
        });
        let report = recorder.stop().unwrap();
        assert_eq!(statistics(&report, "execute: RenderPass").count, 3);
        assert_eq!(statistics(&report, "execute: Blit").count, 1);
        assert!(report.chrome_trace().is_none());
    }

    /// An async span is entered once per poll: its time is the polls',
    /// not the waits between them.
    #[test]
    fn a_span_entered_several_times_adds_up_its_stretches() {
        let recorder = ScopeRecorder::new();
        with_recorder(&recorder, || {
            recorder.start(false);
            let span = tracing::info_span!("polled");
            for _ in 0..2 {
                let _entered = span.enter();
                std::thread::sleep(Duration::from_millis(5));
            }
            std::thread::sleep(Duration::from_millis(30));
            drop(span);
        });
        let report = recorder.stop().unwrap();
        let polled = statistics(&report, "polled");
        assert_eq!(polled.count, 1);
        assert!(polled.total_ms >= 10.0 && polled.total_ms < 30.0, "{polled:?}");
    }

    #[test]
    fn a_trace_chains_a_task_s_slices() {
        let recorder = ScopeRecorder::new();
        with_recorder(&recorder, || {
            recorder.start(true);
            for _ in 0..3 {
                let _scope = tracing::info_span!("task", kind = "Compile", task = 7_u64).entered();
            }
        });
        let trace: Value = serde_json::from_str(&recorder.stop().unwrap().chrome_trace().unwrap())
            .unwrap();
        let events = trace["traceEvents"].as_array().unwrap();
        let count = |phase: &str| events.iter().filter(|event| event["ph"] == phase).count();
        assert_eq!(count("X"), 3);
        assert_eq!((count("s"), count("t"), count("f")), (1, 1, 1));
    }
}
