//! Ops whose work is a job, under a spawner that holds every job until the
//! test releases it: what a `Live` pull shows meanwhile, what an `Await` one
//! returns, and who shares a job.

use super::*;
use crate::jobs::{
    Await, AwaitedEvaluation, Job, JobCompleter, JobHandle, JobPriority, Live, LiveEvaluation,
    Spawn,
};
use crate::operations::OpEmbeddedFile;
use crate::{OpOutcome, OpProfiler};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Mutex;
use std::task::{Context, Waker};
use utils::lock;

mod read_back;
mod sorted_table;

/// Holds each job it is given until `release`.
#[derive(Debug, Default)]
struct HeldSpawn {
    held: Mutex<Vec<HeldJob>>,
    spawned: Mutex<usize>,
}

struct HeldJob(Job, JobCompleter);

impl std::fmt::Debug for HeldJob {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(formatter)
    }
}

impl Spawn for HeldSpawn {
    fn spawn(&self, _kind: OperationKind, _priority: JobPriority, job: Job) -> JobHandle {
        let (handle, completer) = JobHandle::new();
        lock(&self.held).push(HeldJob(job, completer));
        *lock(&self.spawned) += 1;
        handle
    }

    fn is_inline(&self) -> bool {
        false
    }
}

impl HeldSpawn {
    /// Runs every job held, the first spawned first.
    fn release(&self) {
        let held = std::mem::take(&mut *lock(&self.held));
        for HeldJob(job, completer) in held {
            completer.complete(job.work.run_blocking());
        }
    }

    /// Fails every job held, as a device lost mid-readback would.
    fn fail(&self) {
        let held = std::mem::take(&mut *lock(&self.held));
        for HeldJob(_, completer) in held {
            completer.complete(Err(utils::internal_error!("the job failed")));
        }
    }

    fn spawned(&self) -> usize {
        *lock(&self.spawned)
    }
}

fn runtime_holding_jobs() -> (Runtime, Arc<HeldSpawn>) {
    let mut runtime = Runtime::new_headless().unwrap();
    let spawner = Arc::new(HeldSpawn::default());
    runtime.set_spawner(spawner.clone());
    (runtime, spawner)
}

/// A `size` x `size` PNG of one `color`, in `folder`.
fn image_file(folder: &Path, name: &str, color: [u8; 4], size: u32) -> PathBuf {
    let path = folder.join(name);
    image::RgbaImage::from_pixel(size, size, image::Rgba(color))
        .save(&path)
        .unwrap();
    path
}

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const TRANSPARENT: [u8; 4] = [0, 0, 0, 0];

/// The image at the path the `path` variable holds, decoded: neither the
/// read nor the decode warms, so both are jobs at the first frame.
fn decoded_file(content_hash: Option<u64>) -> Arc<Executable> {
    let mut functions = ExecutableBuilder::new();
    let mut pool = Pool::default();
    let path = stored(&mut pool, "path", DataType::PATH);
    let entry = DataFunctionCode {
        operations: load_image(&mut functions, path, content_hash).into(),
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::new(),
        outputs: vec![DataFunctionOutput::untyped(output_of(1))],
        ..DataFunctionCode::default()
    };
    Arc::new(functions.finish(entry).unwrap())
}

fn set_path(simulation: &mut Simulation, path: &Path) {
    set(simulation, "path", Value::Path(PathValue::new(path)));
}

fn set_tint(simulation: &mut Simulation, color: Value) {
    set(simulation, "tint", color);
}

/// Steps and renders one `Live` frame: its output's key and first pixel,
/// and whether it was loading.
fn live_frame(runtime: &mut Runtime, simulation: &mut Simulation) -> (Key, [u8; 4], bool) {
    let stepped = runtime
        .step::<Live>(simulation, &roles_at(size()), None)
        .unwrap();
    let rendered = runtime
        .render::<Live>(simulation, &roles_at(size()), None)
        .unwrap();
    let loading = matches!(rendered, LiveEvaluation::Loading(_));
    assert_eq!(loading, matches!(stepped, LiveEvaluation::Loading(_)));
    let image = only_image(rendered.into_value());
    (image.key(), first_pixel(runtime, &image), loading)
}

fn is_ready(jobs: &mut crate::PendingJobs) -> bool {
    let mut context = Context::from_waker(Waker::noop());
    Pin::new(jobs).poll(&mut context).is_ready()
}

/// What the user sees is loading, not fast: the profile must say so.
#[test]
fn a_profiled_live_frame_of_a_loading_image_says_it_is_pending() {
    let folder = tempfile::tempdir().unwrap();
    let red = image_file(folder.path(), "red.png", RED, 4);
    let (mut runtime, _spawner) = runtime_holding_jobs();
    let mut simulation = runtime.instantiate(decoded_file(None)).unwrap();
    set_path(&mut simulation, &red);
    let mut profiler = OpProfiler::new();
    runtime
        .step::<Live>(&mut simulation, &roles_at(size()), Some(&mut profiler))
        .unwrap();
    let profile = profiler.latest(PullKind::Step).unwrap();
    assert!(
        profile
            .samples
            .iter()
            .any(|sample| sample.outcome == OpOutcome::Pending),
        "{profile:?}"
    );
}

#[test]
fn a_first_load_serves_the_image_placeholder_until_both_jobs_are_done() {
    let folder = tempfile::tempdir().unwrap();
    let red = image_file(folder.path(), "red.png", RED, 4);
    let (mut runtime, spawner) = runtime_holding_jobs();
    let mut simulation = runtime.instantiate(decoded_file(None)).unwrap();
    set_path(&mut simulation, &red);

    // The file read is pending: its decode serves the image placeholder.
    let (_, pixel, loading) = live_frame(&mut runtime, &mut simulation);
    assert_eq!((pixel, loading), (TRANSPARENT, true));
    spawner.release();
    // The decode is pending: its own placeholder.
    let (_, pixel, loading) = live_frame(&mut runtime, &mut simulation);
    assert_eq!((pixel, loading), (TRANSPARENT, true));
    spawner.release();
    let (_, pixel, loading) = live_frame(&mut runtime, &mut simulation);
    assert_eq!((pixel, loading), (RED, false));
}

/// An empty path is no file picked: nothing is read, and the match takes
/// its case for none, a transparent image: an empty value, so no warning.
#[test]
fn no_file_picked_shows_a_transparent_image() {
    let (mut runtime, spawner) = runtime_holding_jobs();
    let mut simulation = runtime.instantiate(decoded_file(None)).unwrap();
    set_path(&mut simulation, Path::new(""));
    let mut pixel = RED;
    let mut loading = true;
    while loading {
        spawner.release();
        (_, pixel, loading) = live_frame(&mut runtime, &mut simulation);
    }
    assert_eq!(pixel, TRANSPARENT);
    assert!(simulation.warnings().is_empty());
    // The read, and nothing to decode.
    assert_eq!(spawner.spawned(), 1);
}

/// The decoded image's size, drawn in the colour of the stored value `tint`.
fn tinted_at_the_size_of_a_file() -> Arc<Executable> {
    let mut functions = ExecutableBuilder::new();
    let mut pool = Pool::default();
    let path = stored(&mut pool, "path", DataType::PATH);
    let tint = stored(&mut pool, "tint", DataType::COLOR);
    let [read, image] = load_image(&mut functions, path, None);
    let entry = DataFunctionCode {
        operations: vec![
            read,
            image,
            Operation::ImageSize(OpImageSize {
                image: InputPin::new(output_of(1)),
            }),
            flat_color(tint, output_of(2)),
        ],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::new(),
        outputs: vec![DataFunctionOutput::untyped(output_of(3))],
        ..DataFunctionCode::default()
    };
    Arc::new(functions.finish(entry).unwrap())
}

#[test]
fn live_serves_the_previous_file_under_its_old_key_while_the_next_one_loads() {
    let folder = tempfile::tempdir().unwrap();
    let small_red = image_file(folder.path(), "red.png", RED, 2);
    let green_file = image_file(folder.path(), "green.png", GREEN, 4);
    let (mut runtime, spawner) = runtime_holding_jobs();
    let mut simulation = runtime.instantiate(tinted_at_the_size_of_a_file()).unwrap();
    set_path(&mut simulation, &small_red);
    set_tint(&mut simulation, red());
    while live_frame(&mut runtime, &mut simulation).2 {
        spawner.release();
    }
    let (from_red_file, _, _) = live_frame(&mut runtime, &mut simulation);

    set_path(&mut simulation, &green_file);
    let (key, pixel, loading) = live_frame(&mut runtime, &mut simulation);
    assert!(loading);
    assert_eq!(pixel, RED);
    // Keyed by the file it was computed from, so it is found, not run.
    assert_eq!(key, from_red_file);
    assert_eq!(simulation.state.executed_ops(), []);

    // The frame's other ops still run, from the previous file, which is
    // neither read nor decoded again: the match makes its call again, whose
    // decode is found.
    set_tint(&mut simulation, green());
    let (key, pixel, loading) = live_frame(&mut runtime, &mut simulation);
    assert!(loading);
    assert_eq!(pixel, GREEN);
    assert_ne!(key, from_red_file);
    let executed = simulation.state.executed_ops();
    assert!(executed.contains(&OpIndex(3)));
    assert!(!executed.contains(&OpIndex(0)));
    assert!(
        lock(&simulation.state.executed)
            .iter()
            .all(|(path, _)| *path == CallPath::entry())
    );

    // The read, then the decode.
    let mut loading = true;
    let mut key = from_red_file;
    while loading {
        spawner.release();
        (key, _, loading) = live_frame(&mut runtime, &mut simulation);
    }
    // Keyed by the new file: computed again.
    assert!(simulation.state.executed_ops().contains(&OpIndex(3)));
    assert_ne!(key, from_red_file);
}

/// The frame of the test clip at the time the `time` variable holds, given
/// its span.
fn video_frame_spanned() -> Arc<Executable> {
    let mut pool = Pool::default();
    let path = constant(
        &mut pool,
        Value::Path(PathValue::new(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/test-videos/counter.webm"),
        )),
    );
    let time = stored(
        &mut pool,
        "time",
        DataType::of_value(&Value::TimePoint(TimePointValue(0))),
    );
    let ending = constant(&mut pool, VideoEnding::Loop.to_value());
    let outside = constant(&mut pool, Outside::Transparent.to_value());
    executable_of(DataFunctionCode {
        operations: vec![
            Operation::VideoPlayer(OpVideoPlayer {
                path: InputPin::new(path),
                current_time: InputPin::new(time),
                ending: InputPin::new(ending),
                content_hash: None,
            }),
            Operation::SetImageSpan(OpSetImageSpan {
                image: InputPin::new(output_of(0)),
                outside: InputPin::new(outside),
                region: None,
                backdrop: None,
            }),
        ],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        outputs: vec![DataFunctionOutput::untyped(output_of(1))],
        ..DataFunctionCode::default()
    })
}

/// A reader of an op standing in two steps in a row, each time with
/// another done job, computes again from the second: the key it had in the
/// first names what the first stood in with. A video playing stands in
/// every frame with the frame before, and its readers kept what stood in
/// for it the first time: its placeholder, every other frame.
#[test]
fn a_reader_follows_an_op_standing_in_with_another_done_job() {
    let (mut runtime, spawner) = runtime_holding_jobs();
    let mut simulation = runtime.instantiate(video_frame_spanned()).unwrap();
    let mut frame = |simulation: &mut Simulation, tenths_of_a_second: i64| {
        set(
            simulation,
            "time",
            Value::TimePoint(TimePointValue(tenths_of_a_second * 100_000_000)),
        );
        runtime
            .step::<Live>(simulation, &roles_at(size()), None)
            .unwrap();
        let rendered = runtime
            .render::<Live>(simulation, &roles_at(size()), None)
            .unwrap();
        spawner.release();
        let loading = matches!(rendered, LiveEvaluation::Loading(_));
        (only_image(rendered.into_value()).key(), loading)
    };
    let (_, first_loading) = frame(&mut simulation, 0);
    assert!(first_loading, "nothing decoded yet");
    let mut shown = Vec::new();
    for tenths_of_a_second in 1..6 {
        let (key, loading) = frame(&mut simulation, tenths_of_a_second);
        // A frame behind, as it plays: nothing the user waits for.
        assert!(!loading);
        shown.push(key);
    }
    // Each frame shows the one before, decoded since: a new one each time.
    shown.dedup();
    assert_eq!(shown.len(), 5, "{shown:?}");
}

/// The file the `path` variable names, matched: its bytes as they are, or
/// none - then decoded by the entry, out of the match: a decode keyed by a
/// call's output.
fn decoding_a_matched_file() -> Arc<Executable> {
    let mut functions = ExecutableBuilder::new();
    let as_they_are = functions
        .add(DataFunctionCode {
            parameters: BTreeMap::from([(0, Parameter::new(DataType::BYTES))]),
            outputs: vec![DataFunctionOutput::untyped(Operand::Parameter(0))],
            ..DataFunctionCode::default()
        })
        .unwrap();
    let no_bytes = functions
        .add(DataFunctionCode {
            operations: vec![Operation::EmbeddedFile(OpEmbeddedFile {
                data: Arc::new(Vec::new()),
                content_hash: 0,
            })],
            outputs: vec![DataFunctionOutput::untyped(output_of(0))],
            ..DataFunctionCode::default()
        })
        .unwrap();
    let mut pool = Pool::default();
    let path = stored(&mut pool, "path", DataType::PATH);
    let entry = DataFunctionCode {
        operations: vec![
            Operation::LoadFile(OpLoadFile {
                path: InputPin::new(path),
                is_hot_reloaded: false,
                content_hash: None,
            }),
            Operation::MatchOption(OpMatchOption {
                roles: ForwardedRoles::default(),
                option: vec![UntypedInputPin { from: output_of(0) }],
                some: as_they_are,
                none: no_bytes,
                placeholder_while_pending: None,
            }),
            Operation::DecodeImage(OpDecodeImage {
                data: InputPin::new(output_of(1)),
                pixels: FilePixels::Color,
            }),
        ],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::new(),
        outputs: vec![DataFunctionOutput::untyped(output_of(2))],
        ..DataFunctionCode::default()
    };
    Arc::new(functions.finish(entry).unwrap())
}

/// The match is decided once the file is read, and keyed by its case: the
/// decode reading it is a job like any other, found again once done.
#[test]
fn a_live_decode_of_a_matched_file_is_found_once_done() {
    let folder = tempfile::tempdir().unwrap();
    let red = image_file(folder.path(), "red.png", RED, 4);
    let (mut runtime, spawner) = runtime_holding_jobs();
    let mut simulation = runtime.instantiate(decoding_a_matched_file()).unwrap();
    set_path(&mut simulation, &red);
    let mut pixel = TRANSPARENT;
    let mut loading = true;
    while loading {
        spawner.release();
        (_, pixel, loading) = live_frame(&mut runtime, &mut simulation);
    }
    assert_eq!(pixel, RED);
    let (_, pixel, loading) = live_frame(&mut runtime, &mut simulation);
    assert_eq!((pixel, loading), (RED, false));
    assert_eq!(executed_anywhere(&simulation), 0);
}

/// A switcher of one scene loading the file the `path` variable names,
/// selected through an op by the float variable `scene`.
fn switching_to_a_loading_scene_by_an_op() -> Arc<Executable> {
    let mut functions = ExecutableBuilder::new();
    let scene = {
        let mut pool = Pool::default();
        let path = stored(&mut pool, "path", DataType::PATH);
        let operations = load_image(&mut functions, path, None).into();
        functions
            .add(DataFunctionCode {
                operations,
                constants: pool.constants,
                stored_reads: pool.stored_reads,
                parameters: BTreeMap::new(),
                outputs: vec![DataFunctionOutput::untyped(output_of(1))],
                ..DataFunctionCode::default()
            })
            .unwrap()
    };
    let mut pool = Pool::default();
    let selector = int_from_an_op(&mut pool, "scene");
    let entry = DataFunctionCode {
        operations: vec![
            selector,
            Operation::Switcher(OpSwitcher {
                active_scene: InputPin::new(output_of(0)),
                scenes: vec![scene],
                transition: None,
                roles: ForwardedRoles::default(),
            }),
        ],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::new(),
        outputs: vec![DataFunctionOutput::untyped(output_of(1))],
        ..DataFunctionCode::default()
    };
    Arc::new(functions.finish(entry).unwrap())
}

/// The switcher is keyed by its scene's stand-in, which holds while the file
/// loads: nothing runs again meanwhile.
#[test]
fn a_switcher_selected_by_an_op_shows_its_loading_scenes_stand_in_and_runs_nothing_more() {
    let folder = tempfile::tempdir().unwrap();
    let red = image_file(folder.path(), "red.png", RED, 4);
    let (mut runtime, spawner) = runtime_holding_jobs();
    let mut simulation = runtime
        .instantiate(switching_to_a_loading_scene_by_an_op())
        .unwrap();
    set_path(&mut simulation, &red);
    set_float(&mut simulation, "scene", 0.0);
    let (_, pixel, loading) = live_frame(&mut runtime, &mut simulation);
    assert_eq!((pixel, loading), (TRANSPARENT, true));
    let (_, pixel, loading) = live_frame(&mut runtime, &mut simulation);
    assert_eq!((pixel, loading), (TRANSPARENT, true));
    assert_eq!(executed_anywhere(&simulation), 0);
    let mut loading = true;
    let mut pixel = TRANSPARENT;
    while loading {
        spawner.release();
        (_, pixel, loading) = live_frame(&mut runtime, &mut simulation);
    }
    assert_eq!(pixel, RED);
}

/// The app says the file changed: it is read again, the previous image
/// shown meanwhile, with no new simulation.
#[test]
fn a_changed_file_shows_once_read_again_its_previous_image_meanwhile() {
    let folder = tempfile::tempdir().unwrap();
    let path = image_file(folder.path(), "image.png", RED, 4);
    let (mut runtime, spawner) = runtime_holding_jobs();
    let mut simulation = runtime.instantiate(decoded_file(None)).unwrap();
    set_path(&mut simulation, &path);
    while live_frame(&mut runtime, &mut simulation).2 {
        spawner.release();
    }
    image_file(folder.path(), "image.png", GREEN, 4);
    runtime.files_changed([path.clone()]);
    let (_, pixel, loading) = live_frame(&mut runtime, &mut simulation);
    assert_eq!((pixel, loading), (RED, true));
    let mut pixel = RED;
    let mut loading = true;
    while loading {
        spawner.release();
        (_, pixel, loading) = live_frame(&mut runtime, &mut simulation);
    }
    assert_eq!(pixel, GREEN);
}

#[test]
fn await_returns_pending_then_the_image_once_the_jobs_are_done() {
    let folder = tempfile::tempdir().unwrap();
    let red = image_file(folder.path(), "red.png", RED, 4);
    let (mut runtime, spawner) = runtime_holding_jobs();
    let mut simulation = runtime.instantiate(decoded_file(None)).unwrap();
    set_path(&mut simulation, &red);
    let step = |runtime: &mut Runtime, simulation: &mut Simulation| {
        runtime
            .step::<Await>(simulation, &roles_at(size()), None)
            .unwrap()
    };

    for _ in 0..2 {
        let AwaitedEvaluation::Pending(mut jobs) = step(&mut runtime, &mut simulation) else {
            panic!("the file read, then its decode, is pending");
        };
        assert!(!is_ready(&mut jobs));
        spawner.release();
        assert!(is_ready(&mut jobs));
    }
    assert!(matches!(
        step(&mut runtime, &mut simulation),
        AwaitedEvaluation::Done(())
    ));
    // The step pending twice was finished twice: one step.
    assert_eq!(simulation.state.step_count, 1);
    let image = only_image(
        runtime
            .render::<Await>(&simulation, &roles_at(size()), None)
            .unwrap()
            .into_done()
            .unwrap(),
    );
    assert_eq!(first_pixel(&mut runtime, &image), RED);
}

#[test]
fn two_simulations_asking_for_one_file_share_one_job() {
    let folder = tempfile::tempdir().unwrap();
    let red = image_file(folder.path(), "red.png", RED, 4);
    let (mut runtime, spawner) = runtime_holding_jobs();
    // Hashed: one key, whichever simulation reads it.
    let mut first = runtime.instantiate(decoded_file(Some(1))).unwrap();
    let mut second = runtime.instantiate(decoded_file(Some(1))).unwrap();
    set_path(&mut first, &red);
    set_path(&mut second, &red);
    live_frame(&mut runtime, &mut first);
    live_frame(&mut runtime, &mut second);
    assert_eq!(spawner.spawned(), 1);
    spawner.release();
    live_frame(&mut runtime, &mut first);
    live_frame(&mut runtime, &mut second);
    assert_eq!(spawner.spawned(), 2);
}

/// The decode is in a case of the match, a call, which the warm-up makes:
/// its option is warmed and its cases read nothing a frame provides.
#[test]
fn the_warm_up_runs_its_jobs_at_once() {
    let folder = tempfile::tempdir().unwrap();
    let red = image_file(folder.path(), "red.png", RED, 4);
    let mut functions = ExecutableBuilder::new();
    let mut pool = Pool::default();
    let path = constant(&mut pool, Value::Path(PathValue::new(&red)));
    let entry = DataFunctionCode {
        operations: load_image(&mut functions, path, Some(1)).into(),
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::new(),
        outputs: vec![DataFunctionOutput::untyped(output_of(1))],
        ..DataFunctionCode::default()
    };
    let executable = Arc::new(functions.finish(entry).unwrap());
    let (mut runtime, spawner) = runtime_holding_jobs();
    let mut simulation = runtime.instantiate(executable).unwrap();
    assert_eq!(simulation.loaded.warmed_ops(), [OpIndex(0), OpIndex(1)]);
    let (_, pixel, loading) = live_frame(&mut runtime, &mut simulation);
    assert_eq!((pixel, loading), (RED, false));
    assert_eq!(spawner.spawned(), 0);
}

/// What the entry shows is a scene's - a call - whose file is loading: the
/// call's output, made from a placeholder, is keyed by it, and so is not
/// kept as the call's once the file is there.
#[test]
fn a_call_showing_a_loading_scene_runs_again_once_it_is_loaded() {
    let folder = tempfile::tempdir().unwrap();
    let red = image_file(folder.path(), "red.png", RED, 4);
    let mut functions = ExecutableBuilder::new();
    let scene = {
        let mut pool = Pool::default();
        let path = stored(&mut pool, "path", DataType::PATH);
        let operations = load_image(&mut functions, path, None).into();
        functions
            .add(DataFunctionCode {
                operations,
                constants: pool.constants,
                stored_reads: pool.stored_reads,
                parameters: BTreeMap::new(),
                outputs: vec![DataFunctionOutput::untyped(output_of(1))],
                ..DataFunctionCode::default()
            })
            .unwrap()
    };
    let entry = DataFunctionCode {
        operations: vec![Operation::Call(OpCall {
            function: scene,
            arguments: vec![],
            call_site: None,
            rate: CallRate::EveryFrame,
        })],
        outputs: vec![DataFunctionOutput::untyped(output_of(0))],
        ..DataFunctionCode::default()
    };
    let (mut runtime, spawner) = runtime_holding_jobs();
    let mut simulation = runtime
        .instantiate(Arc::new(functions.finish(entry).unwrap()))
        .unwrap();
    set_path(&mut simulation, &red);

    let (loading_key, pixel, loading) = live_frame(&mut runtime, &mut simulation);
    assert_eq!((pixel, loading), (TRANSPARENT, true));
    let mut loading = true;
    let mut frame = (loading_key, pixel);
    while loading {
        spawner.release();
        let (key, pixel, still_loading) = live_frame(&mut runtime, &mut simulation);
        (frame, loading) = ((key, pixel), still_loading);
    }
    assert_eq!(frame.1, RED);
    assert_ne!(frame.0, loading_key);
}

#[test]
fn a_failed_job_is_retried_on_the_next_pull() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("red.png");
    let (mut runtime, spawner) = runtime_holding_jobs();
    let mut simulation = runtime.instantiate(decoded_file(None)).unwrap();
    set_path(&mut simulation, &path);

    live_frame(&mut runtime, &mut simulation);
    // The file is not there yet.
    spawner.release();
    let failed = runtime.step::<Live>(&mut simulation, &roles_at(size()), None);
    assert!(failed.is_err());

    image_file(folder.path(), "red.png", RED, 4);
    let (_, _, loading) = live_frame(&mut runtime, &mut simulation);
    assert!(loading);
    assert_eq!(spawner.spawned(), 2);
    let mut pixel = TRANSPARENT;
    let mut loading = true;
    while loading {
        spawner.release();
        (_, pixel, loading) = live_frame(&mut runtime, &mut simulation);
    }
    assert_eq!(pixel, RED);
}

/// A recompiled graph is a new simulation, with nothing of its own from
/// before: the file another simulation loaded is found in the store, and no
/// placeholder shows meanwhile.
#[test]
fn a_new_simulation_finds_a_file_another_one_loaded_without_a_placeholder() {
    let folder = tempfile::tempdir().unwrap();
    let red = image_file(folder.path(), "red.png", RED, 4);
    let (mut runtime, spawner) = runtime_holding_jobs();
    // Hashed: one key, whichever simulation reads it.
    let mut first = runtime.instantiate(decoded_file(Some(1))).unwrap();
    set_path(&mut first, &red);
    while live_frame(&mut runtime, &mut first).2 {
        spawner.release();
    }
    let spawned = spawner.spawned();

    let mut second = runtime.instantiate(decoded_file(Some(1))).unwrap();
    set_path(&mut second, &red);
    let (_, pixel, loading) = live_frame(&mut runtime, &mut second);
    assert_eq!((pixel, loading), (RED, false));
    assert_eq!(spawner.spawned(), spawned);
}

/// The entry reads the size of what a scene loading a file outputs.
fn sized_by_a_loading_scene() -> Arc<Executable> {
    let mut functions = ExecutableBuilder::new();
    let scene = {
        let mut pool = Pool::default();
        let path = stored(&mut pool, "path", DataType::PATH);
        let operations = load_image(&mut functions, path, None).into();
        functions
            .add(DataFunctionCode {
                operations,
                constants: pool.constants,
                stored_reads: pool.stored_reads,
                parameters: BTreeMap::new(),
                outputs: vec![DataFunctionOutput::untyped(output_of(1))],
                ..DataFunctionCode::default()
            })
            .unwrap()
    };
    let mut pool = Pool::default();
    let color = constant(&mut pool, red());
    let entry = DataFunctionCode {
        operations: vec![
            Operation::Call(OpCall {
                function: scene,
                arguments: vec![],
                call_site: None,
                rate: CallRate::EveryFrame,
            }),
            Operation::ImageSize(OpImageSize {
                image: InputPin::new(output_of(0)),
            }),
            flat_color(color, output_of(1)),
        ],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::new(),
        outputs: vec![DataFunctionOutput::untyped(output_of(2))],
        ..DataFunctionCode::default()
    };
    Arc::new(functions.finish(entry).unwrap())
}

#[test]
fn await_with_a_pending_callee_runs_nothing_that_reads_the_call() {
    let folder = tempfile::tempdir().unwrap();
    let red = image_file(folder.path(), "red.png", RED, 4);
    let (mut runtime, spawner) = runtime_holding_jobs();
    let mut simulation = runtime.instantiate(sized_by_a_loading_scene()).unwrap();
    set_path(&mut simulation, &red);
    let step = |runtime: &mut Runtime, simulation: &mut Simulation| {
        runtime
            .step::<Await>(simulation, &roles_at(size()), None)
            .unwrap()
    };

    while let AwaitedEvaluation::Pending(_) = step(&mut runtime, &mut simulation) {
        assert_eq!(simulation.state.executed_ops(), []);
        spawner.release();
    }
    assert!(simulation.state.executed_ops().contains(&OpIndex(2)));
}

/// A pull starting a job asks the store for every key once: an output on a
/// path the load does not touch is published when asked for again, in the
/// step that starts the next file's read.
#[test]
fn a_pull_starting_a_job_asks_the_store_once_per_key() {
    const STATE: StateId = StateId(5);
    let folder = tempfile::tempdir().unwrap();
    let red_file = image_file(folder.path(), "red.png", RED, 4);
    let green_file = image_file(folder.path(), "green.png", GREEN, 4);
    let mut pool = Pool::default();
    let path = stored(&mut pool, "path", DataType::PATH);
    let width = stored(&mut pool, "width", DataType::INTEGER);
    let height = constant(&mut pool, Value::Integer(IntegerValue(4)));
    let tint = stored(&mut pool, "tint", DataType::COLOR);
    let mut functions = ExecutableBuilder::new();
    let [read, image] = load_image(&mut functions, path, None);
    let mut entry = DataFunctionCode {
        operations: vec![
            read,
            image,
            Operation::StateWrite(OpStateWrite {
                seed_arguments: Vec::new(),
                id: STATE,
                next: UntypedInputPin { from: output_of(1) },
            }),
            Operation::ImageSizeFromComponents(OpImageSizeFromComponents {
                width: InputPin::new(width),
                height: InputPin::new(height),
            }),
            flat_color(tint, output_of(3)),
        ],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::new(),
        outputs: vec![DataFunctionOutput::untyped(output_of(4))],
        ..DataFunctionCode::default()
    };
    declare_image_state(&mut functions, &mut entry, STATE, red());
    let (mut runtime, _held_forever) = runtime_holding_jobs();
    let mut simulation = runtime
        .instantiate(Arc::new(functions.finish(entry).unwrap()))
        .unwrap();
    set(&mut simulation, "width", Value::Integer(IntegerValue(4)));
    for (tint, file) in [
        (red(), &red_file),
        (green(), &green_file),
        (red(), &green_file),
    ] {
        set_tint(&mut simulation, tint);
        set_path(&mut simulation, file);
        // The file feeds a sink, which only the step pulls.
        let stepped = runtime
            .step::<Live>(&mut simulation, &roles_at(size()), None)
            .unwrap();
        assert!(matches!(stepped, LiveEvaluation::Loading(())));
        runtime
            .render::<Live>(&simulation, &roles_at(size()), None)
            .unwrap();
    }
    // The size, asked for in the two frames before, was published by the
    // second: only the color runs.
    assert_eq!(simulation.state.executed_ops(), [OpIndex(4)]);
}

/// A recompile while a file loads takes the load in flight: the new
/// simulation finds the job running, rather than reading the file again,
/// and shows the file once it is done.
#[test]
fn a_job_in_flight_goes_on_in_the_simulation_taking_its_state() {
    let folder = tempfile::tempdir().unwrap();
    let red = image_file(folder.path(), "red.png", RED, 4);
    let (mut runtime, spawner) = runtime_holding_jobs();
    let mut previous = runtime.instantiate(decoded_file(Some(1))).unwrap();
    set_path(&mut previous, &red);
    assert!(live_frame(&mut runtime, &mut previous).2);
    assert_eq!(spawner.spawned(), 1);

    let mut simulation = runtime.instantiate(decoded_file(Some(1))).unwrap();
    simulation.take_state_from(previous).unwrap();
    assert!(live_frame(&mut runtime, &mut simulation).2);
    assert_eq!(spawner.spawned(), 1);
    let mut loading = true;
    let mut pixel = TRANSPARENT;
    while loading {
        spawner.release();
        (_, pixel, loading) = live_frame(&mut runtime, &mut simulation);
    }
    assert_eq!(pixel, RED);
}

/// A lending chain whose write waits on a job runs none of its ops, though a
/// write landing this step reads one: the chain's first op would take the
/// lent entry, which the write would never give back. The step finishing
/// once the job is done goes on from where the state was.
#[test]
fn a_lending_chain_waiting_on_a_job_keeps_its_state() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("read.txt");
    std::fs::write(&file, "read").unwrap();
    let (mut runtime, spawner) = runtime_holding_jobs();
    let mut simulation = runtime
        .instantiate(incremented_twice_through_a_file())
        .unwrap();
    let mut frame_with_path = |path: &Path| {
        set(&mut simulation, "path", Value::Path(PathValue::new(path)));
        let step = |runtime: &mut Runtime, simulation: &mut Simulation| {
            runtime
                .step::<Await>(simulation, &roles_at(size()), None)
                .unwrap()
        };
        // Waiting on the file's read, the witness's write reading the
        // chain's first op.
        assert!(matches!(
            step(&mut runtime, &mut simulation),
            AwaitedEvaluation::Pending(_)
        ));
        spawner.release();
        step(&mut runtime, &mut simulation).into_done().unwrap();
        let shown = runtime
            .render::<Await>(&simulation, &roles_at(size()), None)
            .unwrap()
            .into_done()
            .unwrap();
        only_number(shown)
    };
    assert_eq!(frame_with_path(Path::new("")), 2.0);
    assert_eq!(frame_with_path(&file), 4.0);
}

/// A number state, seeded with 0, read 1 step ago (op 0), plus one (op 1),
/// then plus one again by a call (op 3) also passed what the file at the
/// stored `path` holds (op 2), written (op 4), and shown 0 steps ago (op 6).
/// Another state, the witness, is written what op 1 gave (op 5).
fn incremented_twice_through_a_file() -> Arc<Executable> {
    const STATE: StateId = StateId(0);
    const WITNESS: StateId = StateId(1);
    let mut functions = ExecutableBuilder::new();
    let zero = {
        let mut pool = Pool::default();
        let zero = constant(&mut pool, Value::Number(NumberValue(0.0)));
        functions
            .add(DataFunctionCode {
                outputs: vec![DataFunctionOutput::untyped(zero)],
                constants: pool.constants,
                ..DataFunctionCode::default()
            })
            .unwrap()
    };
    let plus_one = |from: Operand| {
        Operation::MathExpression(OpMathExpression {
            segments: bake_template("{x} + 1", &["x"]).unwrap(),
            inputs: vec![InputPin::new(from)],
        })
    };
    let incremented = functions
        .add(DataFunctionCode {
            operations: vec![plus_one(Operand::Parameter(0))],
            parameters: BTreeMap::from([
                (0, Parameter::new(DataType::NUMBER)),
                (1, Parameter::new(DataType::BYTES.optional())),
            ]),
            outputs: vec![DataFunctionOutput::untyped(output_of(0))],
            ..DataFunctionCode::default()
        })
        .unwrap();
    let mut pool = Pool::default();
    let read = |pool: &mut Pool, steps_ago: i64| {
        Operation::StateRead(OpStateRead {
            id: STATE,
            steps_ago: InputPin::new(constant(pool, Value::Integer(IntegerValue(steps_ago)))),
            seed_arguments: Vec::new(),
            roles: ForwardedRoles::default(),
        })
    };
    let path = stored(&mut pool, "path", DataType::PATH);
    let operations = vec![
        read(&mut pool, 1),
        plus_one(output_of(0)),
        load_file(path),
        Operation::Call(OpCall {
            function: incremented,
            arguments: vec![
                UntypedInputPin { from: output_of(1) },
                UntypedInputPin { from: output_of(2) },
            ],
            call_site: None,
            rate: CallRate::EveryFrame,
        }),
        Operation::StateWrite(OpStateWrite {
            id: STATE,
            next: UntypedInputPin { from: output_of(3) },
            seed_arguments: Vec::new(),
        }),
        Operation::StateWrite(OpStateWrite {
            id: WITNESS,
            next: UntypedInputPin { from: output_of(1) },
            seed_arguments: Vec::new(),
        }),
        read(&mut pool, 0),
    ];
    let mut entry = DataFunctionCode {
        outputs: vec![DataFunctionOutput::untyped(output_of(6))],
        operations,
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        ..DataFunctionCode::default()
    };
    for id in [STATE, WITNESS] {
        entry.states.insert(
            id,
            StateDeclaration {
                data_type: DataType::NUMBER,
                history_depth: NonZeroUsize::MIN,
                seed: zero,
                seeded_together_with: Vec::new(),
            },
        );
    }
    Arc::new(functions.finish(entry).unwrap())
}
