//! Timing scopes are `tracing` spans. While a [`Recording`] lives, the
//! [`ScopeRecorder`]'s layer times each span between its enters and exits,
//! and keeps statistics per scope and thread, and optionally a trace; while
//! none lives, its filter disables every span's call site, so a scope costs
//! a few nanoseconds. See `232-Timing Scopes.md`.

use serde::Serialize;
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing::field::{Field, Visit};
use tracing::subscriber::Interest;
use tracing::{Metadata, Subscriber, span};
use tracing_subscriber::layer::{Context, Filter, Layer};
use tracing_subscriber::registry::LookupSpan;
use utils::{DurationHistogram, DurationSummary, in_milliseconds, lock};
use web_time::Instant;

/// A trace stops growing past this many slices, so a recording left on
/// can't take all the memory.
const MAX_TRACE_SLICES: usize = 1_000_000;

/// Records timing scopes on demand. Install [`Self::layer`] once; each
/// [`Self::start`] is a recording of its own, so the editor's window, a
/// command and a report never end each other's.
#[derive(Clone, Default)]
pub struct ScopeRecorder {
    shared: Arc<Shared>,
}

struct Shared {
    /// Tells this recorder's entries apart in a thread's cache, unlike an
    /// address, which a later recorder can reuse.
    id: u64,
    /// Whether a recording of every thread lives, read by the filter on every call site.
    is_recording: AtomicBool,
    /// Whether a flight recording lives.
    is_flying: AtomicBool,
    /// The thread a flight recording keeps the last slices of ([`ScopeRecorder::start_flight`]),
    /// by its [`current_thread_id`]: 0 while none lives.
    flight_thread: AtomicU64,
    /// How many live recordings keep a trace: none, and a span neither
    /// formats its fields nor reaches the thread parts on exit, unless a flight recording keeps
    /// its slices.
    keeping_trace: AtomicUsize,
    recordings: Mutex<Vec<Arc<RecordingData>>>,
    /// Bumped whenever a recording starts or ends, so a thread knows its
    /// cached list of recordings is stale without taking the lock.
    generation: AtomicU64,
}

impl Default for Shared {
    fn default() -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            is_recording: AtomicBool::new(false),
            is_flying: AtomicBool::new(false),
            flight_thread: AtomicU64::new(0),
            keeping_trace: AtomicUsize::new(0),
            recordings: Mutex::new(Vec::new()),
            generation: AtomicU64::new(0),
        }
    }
}

/// Whether a recording keeps every slice, for [`ScopeReport::chrome_trace`],
/// or statistics only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trace {
    Keep,
    Skip,
}

impl Trace {
    pub fn keep_if(keep: bool) -> Self {
        if keep { Self::Keep } else { Self::Skip }
    }
}

/// A recording under way, which ends when dropped or finished.
pub struct Recording {
    shared: Arc<Shared>,
    data: Arc<RecordingData>,
}

struct RecordingData {
    started_at: Instant,
    trace: Trace,
    /// For a flight recording, how long its slices are kept: it keeps no statistics.
    flight_keeps_for: Option<Duration>,
    /// One part per thread that closed or left a span, each locked by its
    /// own thread only, except while a report reads it.
    threads: Mutex<Vec<Arc<Mutex<ThreadPart>>>>,
    /// Counts past [`MAX_TRACE_SLICES`] too: beyond it, the trace was cut.
    trace_slice_count: AtomicUsize,
}

/// What one thread measured for one recording.
struct ThreadPart {
    thread: u64,
    thread_name: String,
    statistics: HashMap<Arc<str>, DurationHistogram>,
    trace_slices: VecDeque<TraceSlice>,
}

/// One stretch of a span between an enter and its exit, on its part's
/// thread.
#[derive(Clone, Debug)]
struct TraceSlice {
    scope: Arc<str>,
    fields: Arc<str>,
    task: Option<u64>,
    start_in_microseconds: f64,
    duration_in_microseconds: f64,
}

#[derive(Clone, Debug, Default)]
struct TraceSlices {
    /// Each with its thread.
    slices: Vec<(u64, TraceSlice)>,
    thread_names: BTreeMap<u64, String>,
    truncated: bool,
}

/// What a recording measured.
#[derive(Clone, Debug, Serialize)]
pub struct ScopeReport {
    pub recorded_in_seconds: f64,
    /// The scopes that took the most time first.
    pub scopes: Vec<ScopeTiming>,
    #[serde(skip)]
    trace: Option<TraceSlices>,
}

/// One scope on one kind of thread. Times are the span's own enters to
/// exits, the scopes nested in it included, and an async span's polls added
/// up, filed under the thread that closed it.
#[derive(Clone, Debug, Serialize)]
pub struct ScopeTiming {
    /// The span's name, and its `kind` field after a colon when it has one:
    /// `execute: Render Pass`.
    pub scope: String,
    /// The thread's name without a trailing index, so the workers of one
    /// lane share a row: `tasks-cpu`.
    pub thread: String,
    pub count: u64,
    pub total_in_milliseconds: f64,
    pub median_in_milliseconds: f64,
    pub p95_in_milliseconds: f64,
    pub max_in_milliseconds: f64,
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

    pub fn start(&self, trace: Trace) -> Recording {
        self.start_recording(trace, None)
    }

    /// A recording of the calling thread alone that keeps the slices that ended within the
    /// last `keeps_for`, and no statistics: cheap enough to stay on, so that what a thread did
    /// just before something went wrong can be read afterwards ([`FlightRecording::slices`]).
    /// `profiling`'s scopes (wgpu's, egui's) are left out: they are too many to stay on. One
    /// at a time per recorder.
    pub fn start_flight(&self, keeps_for: Duration) -> FlightRecording {
        self.shared
            .flight_thread
            .store(current_thread_id(), Ordering::Relaxed);
        FlightRecording(self.start_recording(Trace::Skip, Some(keeps_for)))
    }

    fn start_recording(&self, trace: Trace, flight_keeps_for: Option<Duration>) -> Recording {
        let data = Arc::new(RecordingData {
            started_at: Instant::now(),
            trace,
            flight_keeps_for,
            threads: Mutex::new(Vec::new()),
            trace_slice_count: AtomicUsize::new(0),
        });
        if trace == Trace::Keep {
            self.shared.keeping_trace.fetch_add(1, Ordering::Relaxed);
        }
        self.shared
            .change_recordings(|recordings| recordings.push(data.clone()));
        Recording {
            shared: self.shared.clone(),
            data,
        }
    }
}

impl Shared {
    fn change_recordings(&self, change: impl FnOnce(&mut Vec<Arc<RecordingData>>)) {
        let (is_recording, is_flying) = {
            let mut recordings = lock(&self.recordings);
            change(&mut recordings);
            let is_flight = |data: &Arc<RecordingData>| data.flight_keeps_for.is_some();
            (
                recordings.iter().any(|data| !is_flight(data)),
                recordings.iter().any(is_flight),
            )
        };
        if !is_flying {
            self.flight_thread.store(0, Ordering::Relaxed);
        }
        self.generation.fetch_add(1, Ordering::Release);
        let was_flying = self.is_flying.swap(is_flying, Ordering::Relaxed);
        if self.is_recording.swap(is_recording, Ordering::Relaxed) != is_recording
            || was_flying != is_flying
        {
            tracing::callsite::rebuild_interest_cache();
        }
    }

    /// Whether a span made on the calling thread is a flight recording's.
    fn is_flight_thread(&self) -> bool {
        self.is_flying.load(Ordering::Relaxed)
            && self.flight_thread.load(Ordering::Relaxed) == current_thread_id()
    }

    /// Runs `callback` on this thread's part of every live recording.
    fn with_thread_parts(
        &self,
        callback: impl FnOnce(&[(Arc<RecordingData>, Arc<Mutex<ThreadPart>>)]),
    ) {
        thread_local! {
            static CACHE: RefCell<Vec<ThreadParts>> = const { RefCell::new(Vec::new()) };
        }
        let generation = self.generation.load(Ordering::Acquire);
        // A span closed while the thread's locals are torn down, or by a
        // recorder re-entering its own layer, goes unrecorded rather than
        // panic.
        let _ = CACHE.try_with(|cache| {
            let Ok(mut cache) = cache.try_borrow_mut() else {
                return;
            };
            if !cache.iter().any(|parts| parts.recorder == self.id) {
                cache.push(ThreadParts {
                    recorder: self.id,
                    generation: u64::MAX,
                    parts: Vec::new(),
                });
            }
            let Some(parts) = cache.iter_mut().find(|parts| parts.recorder == self.id) else {
                return;
            };
            if parts.generation != generation {
                parts.refresh(self, generation);
            }
            callback(&parts.parts);
        });
    }
}

/// A thread's cached view of one recorder's live recordings, and its part
/// of each.
struct ThreadParts {
    recorder: u64,
    generation: u64,
    parts: Vec<(Arc<RecordingData>, Arc<Mutex<ThreadPart>>)>,
}

impl ThreadParts {
    fn refresh(&mut self, shared: &Shared, generation: u64) {
        let live = lock(&shared.recordings).clone();
        let mut old = std::mem::take(&mut self.parts);
        for recording in live {
            let part = match old
                .iter()
                .position(|(data, _)| Arc::ptr_eq(data, &recording))
            {
                Some(index) => old.swap_remove(index).1,
                None => {
                    let (thread, thread_name) = current_thread_id_and_name();
                    let part = Arc::new(Mutex::new(ThreadPart {
                        thread,
                        thread_name,
                        statistics: HashMap::new(),
                        trace_slices: VecDeque::new(),
                    }));
                    lock(&recording.threads).push(part.clone());
                    part
                }
            };
            self.parts.push((recording, part));
        }
        self.generation = generation;
    }
}

impl Recording {
    /// What it measured so far, without the trace.
    pub fn snapshot(&self) -> ScopeReport {
        self.data.report(Trace::Skip)
    }

    pub fn trace(&self) -> Trace {
        self.data.trace
    }

    /// Ends it, and what it measured.
    pub fn finish(self) -> ScopeReport {
        self.data.report(self.data.trace)
    }
}

/// A recording [`ScopeRecorder::start_flight`] started, which ends when dropped.
pub struct FlightRecording(Recording);

/// One stretch of a span between an enter and its exit, on a flight recording's thread.
#[derive(Clone, Debug)]
pub struct FlightSlice {
    /// The span's name, and its `kind` after a colon when it has one, as [`ScopeTiming::scope`].
    pub scope: Arc<str>,
    pub entered_at: Instant,
    pub took: Duration,
}

impl FlightRecording {
    /// The slices it kept that overlap `from`..`to`, in the order they ended: a span's slice
    /// after those of the spans nested in it.
    pub fn slices(&self, from: Instant, to: Instant) -> Vec<FlightSlice> {
        let data = &self.0.data;
        let threads = lock(&data.threads);
        let mut slices = Vec::new();
        for part in threads.iter() {
            for slice in &lock(part).trace_slices {
                let entered_at =
                    data.started_at + Duration::from_secs_f64(slice.start_in_microseconds / 1e6);
                let took = Duration::from_secs_f64(slice.duration_in_microseconds / 1e6);
                if entered_at <= to && entered_at + took >= from {
                    slices.push(FlightSlice {
                        scope: slice.scope.clone(),
                        entered_at,
                        took,
                    });
                }
            }
        }
        slices
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        if self.data.trace == Trace::Keep {
            self.shared.keeping_trace.fetch_sub(1, Ordering::Relaxed);
        }
        self.shared.change_recordings(|recordings| {
            recordings.retain(|data| !Arc::ptr_eq(data, &self.data))
        });
    }
}

impl RecordingData {
    /// With `Trace::Keep`, takes the slices out: only [`Recording::finish`]
    /// asks for them, as the recording ends.
    fn report(&self, trace: Trace) -> ScopeReport {
        let mut by_scope_and_thread: HashMap<(Arc<str>, String), DurationHistogram> =
            HashMap::new();
        let mut slices = (trace == Trace::Keep).then(|| TraceSlices {
            truncated: self.trace_slice_count.load(Ordering::Relaxed) > MAX_TRACE_SLICES,
            ..TraceSlices::default()
        });
        for part in lock(&self.threads).iter() {
            let mut part = lock(part);
            let thread = thread_role(&part.thread_name).to_owned();
            for (scope, histogram) in &part.statistics {
                by_scope_and_thread
                    .entry((scope.clone(), thread.clone()))
                    .or_default()
                    .merge(histogram);
            }
            if let Some(slices) = &mut slices {
                slices
                    .thread_names
                    .insert(part.thread, part.thread_name.clone());
                let thread = part.thread;
                slices.slices.extend(
                    std::mem::take(&mut part.trace_slices)
                        .into_iter()
                        .map(|slice| (thread, slice)),
                );
            }
        }
        let mut scopes: Vec<ScopeTiming> = by_scope_and_thread
            .into_iter()
            .map(|((scope, thread), histogram)| {
                let summary = histogram.summary();
                let of = |pick: fn(&DurationSummary) -> f64| summary.as_ref().map_or(0.0, pick);
                ScopeTiming {
                    scope: scope.to_string(),
                    thread,
                    count: histogram.count(),
                    total_in_milliseconds: in_milliseconds(histogram.total()),
                    median_in_milliseconds: of(|summary| summary.median_in_milliseconds),
                    p95_in_milliseconds: of(|summary| summary.p95_in_milliseconds),
                    max_in_milliseconds: of(|summary| summary.max_in_milliseconds),
                }
            })
            .collect();
        scopes.sort_by(|a, b| b.total_in_milliseconds.total_cmp(&a.total_in_milliseconds));
        ScopeReport {
            recorded_in_seconds: self.started_at.elapsed().as_secs_f64(),
            scopes,
            trace: slices,
        }
    }
}

/// `tasks-cpu-3` -> `tasks-cpu`: the threads doing one job share a row.
fn thread_role(name: &str) -> &str {
    let without_index = name.trim_end_matches(|character: char| character.is_ascii_digit());
    if without_index.len() == name.len() {
        return name;
    }
    match without_index.strip_suffix(['-', ' ']) {
        Some(role) if !role.is_empty() => role,
        _ => name,
    }
}

impl ScopeReport {
    /// The recording's trace in the Chrome trace format, which
    /// ui.perfetto.dev opens: one slice per enter-exit of a span, and each
    /// task's slices chained as a flow, from thread to thread. `None` when the
    /// recording kept no trace. Written event by event: a long recording's
    /// trace is large enough that a JSON tree of it would double its memory.
    pub fn chrome_trace(&self) -> Option<String> {
        let trace = self.trace.as_ref()?;
        let mut out = String::from(r#"{"traceEvents":["#);
        let mut first = true;
        let mut push = |event: serde_json::Value| {
            if !first {
                out.push(',');
            }
            first = false;
            let _ = write!(out, "{event}");
        };
        for (thread, name) in &trace.thread_names {
            push(
                json!({"ph": "M", "name": "thread_name", "pid": 1, "tid": thread, "args": {"name": name}}),
            );
        }
        let mut by_task: BTreeMap<u64, Vec<(u64, &TraceSlice)>> = BTreeMap::new();
        for (thread, slice) in &trace.slices {
            push(json!({
                "ph": "X",
                "name": &*slice.scope,
                "pid": 1,
                "tid": thread,
                "ts": slice.start_in_microseconds,
                "dur": slice.duration_in_microseconds,
                "args": {"fields": &*slice.fields},
            }));
            if let Some(task) = slice.task {
                by_task.entry(task).or_default().push((*thread, slice));
            }
        }
        for (task, mut slices) in by_task {
            if slices.len() < 2 {
                continue;
            }
            slices.sort_by(|a, b| {
                a.1.start_in_microseconds
                    .total_cmp(&b.1.start_in_microseconds)
            });
            let last = slices.len() - 1;
            for (index, (thread, slice)) in slices.into_iter().enumerate() {
                let phase = match index {
                    0 => "s",
                    index if index == last => "f",
                    _ => "t",
                };
                push(json!({
                    "ph": phase,
                    "bp": "e",
                    "name": "task",
                    "cat": "task",
                    "id": task,
                    "pid": 1,
                    "tid": thread,
                    "ts": slice.start_in_microseconds,
                }));
            }
        }
        let _ = write!(out, r#"],"truncated":{}}}"#, trace.truncated);
        Some(out)
    }
}

/// Disables every span's call site while nothing records, and every event
/// always: the layer only times spans. While only a flight recording lives, a span is enabled
/// on its thread alone, its call sites asked each time.
struct RecordingFilter {
    shared: Arc<Shared>,
}

impl<S> Filter<S> for RecordingFilter {
    fn enabled(&self, metadata: &Metadata<'_>, _context: &Context<'_, S>) -> bool {
        metadata.is_span()
            && (self.shared.is_recording.load(Ordering::Relaxed)
                || (!is_profiling_scope(metadata) && self.shared.is_flight_thread()))
    }

    fn callsite_enabled(&self, metadata: &'static Metadata<'static>) -> Interest {
        if !metadata.is_span() {
            Interest::never()
        } else if self.shared.is_recording.load(Ordering::Relaxed) {
            Interest::always()
        } else if self.shared.is_flying.load(Ordering::Relaxed) && !is_profiling_scope(metadata) {
            Interest::sometimes()
        } else {
            Interest::never()
        }
    }
}

/// `profiling`'s function scopes (wgpu's, egui's) are all named `function_scope`, with the
/// function's name as their message.
fn is_profiling_scope(metadata: &Metadata<'_>) -> bool {
    metadata.name() == "function_scope"
}

struct RecorderLayer {
    shared: Arc<Shared>,
}

/// What a span keeps while it lives, in its extensions. Shared strings, so
/// each of its trace slices costs a reference count, not a copy.
struct SpanTiming {
    scope: Arc<str>,
    /// Its other fields, formatted only while a recording keeps a trace.
    fields: Arc<str>,
    task: Option<u64>,
    /// A recording started after it would count time from before it began:
    /// only those already under way get it.
    created_at: Instant,
    busy: Duration,
    entered_at: Option<Instant>,
}

impl<S> Layer<S> for RecorderLayer
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_new_span(
        &self,
        attributes: &span::Attributes<'_>,
        id: &span::Id,
        context: Context<'_, S>,
    ) {
        let Some(span) = context.span(id) else {
            return;
        };
        let mut fields = SpanFields {
            keep_others: self.shared.keeping_trace.load(Ordering::Relaxed) > 0,
            ..SpanFields::default()
        };
        attributes.record(&mut fields);
        let metadata = attributes.metadata();
        let name = match fields.message {
            Some(message) if is_profiling_scope(metadata) => message,
            _ => metadata.name().to_owned(),
        };
        // TODO(Profiling) intern the scope per call site and kind if stage B's
        // cost gate shows these allocations, one or two per recorded span.
        let scope = match fields.kind {
            Some(kind) => format!("{name}: {kind}"),
            None => name,
        };
        span.extensions_mut().insert(SpanTiming {
            scope: scope.into(),
            fields: fields.others.into(),
            task: fields.task,
            created_at: Instant::now(),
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
        let exited_at = Instant::now();
        let took = exited_at - entered_at;
        timing.busy += took;
        let is_flight_thread = self.shared.is_flight_thread();
        if self.shared.keeping_trace.load(Ordering::Relaxed) == 0 && !is_flight_thread {
            return;
        }
        self.shared.with_thread_parts(|parts| {
            for (recording, part) in parts {
                if entered_at < recording.started_at {
                    continue;
                }
                let slice = || TraceSlice {
                    scope: timing.scope.clone(),
                    fields: timing.fields.clone(),
                    task: timing.task,
                    start_in_microseconds: (entered_at - recording.started_at).as_secs_f64() * 1e6,
                    duration_in_microseconds: took.as_secs_f64() * 1e6,
                };
                match recording.flight_keeps_for {
                    Some(keeps_for) if is_flight_thread => {
                        let mut part = lock(part);
                        part.trace_slices.push_back(slice());
                        let kept_from = (exited_at.saturating_duration_since(recording.started_at))
                            .saturating_sub(keeps_for)
                            .as_secs_f64()
                            * 1e6;
                        while part.trace_slices.front().is_some_and(|oldest| {
                            oldest.start_in_microseconds + oldest.duration_in_microseconds
                                < kept_from
                        }) {
                            part.trace_slices.pop_front();
                        }
                    }
                    Some(_) => {}
                    None if recording.trace == Trace::Skip => {}
                    None => {
                        if recording.trace_slice_count.fetch_add(1, Ordering::Relaxed)
                            < MAX_TRACE_SLICES
                        {
                            lock(part).trace_slices.push_back(slice());
                        }
                    }
                }
            }
        });
    }

    fn on_close(&self, id: span::Id, context: Context<'_, S>) {
        let Some(span) = context.span(&id) else {
            return;
        };
        let Some(timing) = span.extensions_mut().remove::<SpanTiming>() else {
            return;
        };
        self.shared.with_thread_parts(|parts| {
            for (recording, part) in parts {
                if recording.flight_keeps_for.is_none() && timing.created_at >= recording.started_at
                {
                    lock(part)
                        .statistics
                        .entry(timing.scope.clone())
                        .or_default()
                        .record(timing.busy);
                }
            }
        });
    }
}

/// A small id for the current thread, never 0, which the trace format wants as a number.
fn current_thread_id() -> u64 {
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    thread_local! {
        static ID: Cell<u64> = const { Cell::new(0) };
    }
    ID.with(|id| {
        if id.get() == 0 {
            id.set(NEXT_ID.fetch_add(1, Ordering::Relaxed));
        }
        id.get()
    })
}

/// [`current_thread_id`], and the thread's name.
fn current_thread_id_and_name() -> (u64, String) {
    let id = current_thread_id();
    let name = std::thread::current()
        .name()
        .map_or_else(|| format!("thread {id}"), str::to_owned);
    (id, name)
}

/// What the recorder reads off a span's fields: `kind` refines the scope,
/// `task` chains the trace's slices, and the rest goes to the trace.
#[derive(Default)]
struct SpanFields {
    keep_others: bool,
    kind: Option<String>,
    task: Option<u64>,
    message: Option<String>,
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
            "message" => self.message = Some(format!("{value:?}")),
            "kind" => self.kind = Some(format!("{value:?}")),
            name => self.push_other(name, format_args!("{value:?}")),
        }
    }
}

impl SpanFields {
    fn push_other(&mut self, name: &str, value: impl std::fmt::Display) {
        if !self.keep_others {
            return;
        }
        if !self.others.is_empty() {
            self.others.push(' ');
        }
        let _ = write!(self.others, "{name}={value}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use tracing_subscriber::layer::SubscriberExt;

    fn with_recorder<T>(recorder: &ScopeRecorder, work: impl FnOnce() -> T) -> T {
        let subscriber = tracing_subscriber::registry().with(recorder.layer());
        tracing::subscriber::with_default(subscriber, work)
    }

    fn timing<'a>(report: &'a ScopeReport, scope: &str) -> &'a ScopeTiming {
        report
            .scopes
            .iter()
            .find(|timing| timing.scope == scope)
            .unwrap_or_else(|| panic!("no {scope} in {:?}", report.scopes))
    }

    #[test]
    fn a_recording_counts_each_scope_and_kind() {
        let recorder = ScopeRecorder::new();
        let report = with_recorder(&recorder, || {
            let recording = recorder.start(Trace::Skip);
            for _ in 0..3 {
                let _scope = tracing::info_span!("execute", kind = "Render Pass").entered();
            }
            drop(tracing::info_span!("execute", kind = "Blit").entered());
            recording.finish()
        });
        assert_eq!(timing(&report, "execute: Render Pass").count, 3);
        assert_eq!(timing(&report, "execute: Blit").count, 1);
        assert!(report.chrome_trace().is_none());
    }

    #[test]
    fn two_recordings_measure_independently() {
        let recorder = ScopeRecorder::new();
        with_recorder(&recorder, || {
            let first = recorder.start(Trace::Skip);
            drop(tracing::info_span!("both").entered());
            let second = recorder.start(Trace::Skip);
            drop(tracing::info_span!("both").entered());
            let first = first.finish();
            drop(tracing::info_span!("both").entered());
            let second = second.finish();
            assert_eq!(timing(&first, "both").count, 2);
            assert_eq!(timing(&second, "both").count, 2);
        });
    }

    /// Its time would include stretches from before the recording began.
    #[test]
    fn a_span_opened_before_a_recording_is_not_in_it() {
        let recorder = ScopeRecorder::new();
        with_recorder(&recorder, || {
            let _enables_call_sites = recorder.start(Trace::Skip);
            let early = tracing::info_span!("early");
            drop(early.enter());
            let recording = recorder.start(Trace::Skip);
            drop(early);
            assert!(recording.finish().scopes.is_empty());
        });
    }

    /// An async span is entered once per poll: its time is the polls',
    /// not the waits between them.
    #[test]
    fn a_span_entered_several_times_adds_up_its_stretches() {
        let recorder = ScopeRecorder::new();
        let report = with_recorder(&recorder, || {
            let recording = recorder.start(Trace::Skip);
            let span = tracing::info_span!("polled");
            for _ in 0..2 {
                let _entered = span.enter();
                std::thread::sleep(Duration::from_millis(5));
            }
            std::thread::sleep(Duration::from_millis(300));
            drop(span);
            recording.finish()
        });
        let polled = timing(&report, "polled");
        assert_eq!(polled.count, 1);
        assert!(
            polled.total_in_milliseconds >= 10.0 && polled.total_in_milliseconds < 150.0,
            "{polled:?}"
        );
    }

    #[test]
    fn the_workers_of_one_lane_share_a_row() {
        let recorder = ScopeRecorder::new();
        let subscriber = Arc::new(tracing_subscriber::registry().with(recorder.layer()));
        let recording = recorder.start(Trace::Skip);
        std::thread::scope(|scope| {
            for index in 0..2 {
                let subscriber = subscriber.clone();
                std::thread::Builder::new()
                    .name(format!("worker-{index}"))
                    .spawn_scoped(scope, move || {
                        tracing::subscriber::with_default(subscriber, || {
                            drop(tracing::info_span!("job").entered());
                        });
                    })
                    .unwrap();
            }
        });
        let report = recording.finish();
        let job = timing(&report, "job");
        assert_eq!((job.thread.as_str(), job.count), ("worker", 2));
    }

    /// A flight recording keeps the last slices of its own thread, the older ones dropped as
    /// new ones end, and no statistics.
    #[test]
    fn a_flight_recording_keeps_its_thread_s_last_slices() {
        let recorder = ScopeRecorder::new();
        let subscriber = Arc::new(tracing_subscriber::registry().with(recorder.layer()));
        let keeps_for = Duration::from_millis(200);
        tracing::subscriber::with_default(subscriber.clone(), || {
            let flight = recorder.start_flight(keeps_for);
            let started = Instant::now();
            drop(tracing::info_span!("old").entered());
            std::thread::sleep(keeps_for * 2);
            {
                let _outer = tracing::info_span!("outer").entered();
                drop(tracing::info_span!("execute", kind = "Blit").entered());
            }
            std::thread::scope(|scope| {
                std::thread::Builder::new()
                    .name("elsewhere".to_owned())
                    .spawn_scoped(scope, || {
                        tracing::subscriber::with_default(subscriber.clone(), || {
                            drop(tracing::info_span!("elsewhere").entered());
                        });
                    })
                    .unwrap();
            });
            let scopes: Vec<String> = (flight.slices(started, Instant::now()).into_iter())
                .map(|slice| slice.scope.to_string())
                .collect();
            assert_eq!(scopes, ["execute: Blit", "outer"]);
            assert!(flight.0.snapshot().scopes.is_empty());
        });
    }

    #[test]
    fn a_trace_chains_the_slices_of_one_task() {
        let recorder = ScopeRecorder::new();
        let report = with_recorder(&recorder, || {
            let recording = recorder.start(Trace::Keep);
            for _ in 0..3 {
                let _scope = tracing::info_span!("task", kind = "Compile", task = 7_u64).entered();
            }
            recording.finish()
        });
        let trace: Value = serde_json::from_str(&report.chrome_trace().unwrap()).unwrap();
        let events = trace["traceEvents"].as_array().unwrap();
        let count = |phase: &str| events.iter().filter(|event| event["ph"] == phase).count();
        assert_eq!(count("X"), 3);
        assert_eq!((count("s"), count("t"), count("f")), (1, 1, 1));
    }
}
