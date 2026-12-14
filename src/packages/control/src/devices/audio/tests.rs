use super::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tasks::{Budget, Config};
use utils::user_error;
use web_time::Instant;

/// Input devices a test plugs, unplugs and makes fail, counting the captures opened and those
/// still open.
#[derive(Default)]
struct FakeInputs {
    names: Mutex<Vec<String>>,
    /// The devices that fail to open: another app holding them.
    held: Mutex<Vec<String>>,
    channel_count: AtomicUsize,
    opening_count: AtomicUsize,
    open_count: Arc<AtomicUsize>,
    /// Set on every capture opened: unplugging its device.
    lost: Arc<AtomicBool>,
}

struct FakeCapture {
    ring: Ring,
    name: String,
    open_count: Arc<AtomicUsize>,
    lost: Arc<AtomicBool>,
}

impl Drop for FakeCapture {
    fn drop(&mut self) {
        self.open_count.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Inputs for FakeInputs {
    type Capture = FakeCapture;

    fn listed(&self) -> Result<Vec<String>> {
        Ok(lock(&self.names).clone())
    }

    fn open(&self, choice: &AudioInputChoice, history: Duration) -> Result<FakeCapture> {
        let names = lock(&self.names);
        let name = match choice {
            AudioInputChoice::Default => names.first(),
            AudioInputChoice::Named(name) => names.iter().find(|listed| *listed == name),
        }
        .ok_or_else(|| user_error!("no such device"))?;
        if lock(&self.held).contains(name) {
            return Err(user_error!("'{name}' is held by another app"));
        }
        self.opening_count.fetch_add(1, Ordering::SeqCst);
        self.open_count.fetch_add(1, Ordering::SeqCst);
        self.lost.store(false, Ordering::SeqCst);
        Ok(FakeCapture {
            ring: Ring::new(self.channel_count.load(Ordering::SeqCst), 4, history),
            name: name.clone(),
            open_count: self.open_count.clone(),
            lost: self.lost.clone(),
        })
    }
}

impl Capture for FakeCapture {
    fn ring(&self) -> Ring {
        self.ring.clone()
    }

    fn device_name(&self) -> &str {
        &self.name
    }

    fn failure(&self) -> Option<Error> {
        None
    }

    fn is_device_lost(&self) -> bool {
        self.lost.load(Ordering::SeqCst)
    }

    fn log_events(&mut self) {}
}

impl FakeInputs {
    fn plugged(names: &[&str]) -> Arc<Self> {
        let inputs = Arc::new(Self::default());
        *lock(&inputs.names) = names.iter().map(|name| name.to_string()).collect();
        inputs.channel_count.store(2, Ordering::SeqCst);
        inputs
    }

    fn opening_count(&self) -> usize {
        self.opening_count.load(Ordering::SeqCst)
    }

    fn open_count(&self) -> usize {
        self.open_count.load(Ordering::SeqCst)
    }
}

/// A scheduler with no workers and a clock the test moves, and the clock.
fn tasks() -> (Tasks, Arc<Mutex<Instant>>) {
    let now = Arc::new(Mutex::new(Instant::now()));
    let tasks = Tasks::with_clock(
        Config {
            cpu_workers: 0,
            blocking_workers: 0,
            worker_stack_size: None,
        },
        Arc::new({
            let now = now.clone();
            move || *lock(&now)
        }),
    )
    .unwrap();
    (tasks, now)
}

/// Runs whatever is due on the lanes the task uses, until they run dry.
fn run_due(tasks: &Tasks) {
    for _ in 0..10 {
        let ran = [Lane::Cpu, Lane::Blocking]
            .into_iter()
            .map(|lane| tasks.poll(lane, &mut (), Budget::All).ran.len())
            .sum::<usize>();
        if ran == 0 {
            return;
        }
    }
    panic!("the lanes never run dry");
}

const HISTORY: Duration = Duration::from_secs(1);

#[test]
fn the_device_is_open_only_while_required() {
    let (tasks, _now) = tasks();
    let inputs = FakeInputs::plugged(&["Microphone"]);
    let mut input = AudioInput::of_inputs(inputs.clone(), None);
    run_due(&tasks);
    assert_eq!(inputs.open_count(), 0, "nothing reads the audio");

    input.require(&tasks, Some(HISTORY));
    run_due(&tasks);
    assert_eq!(inputs.open_count(), 1);
    assert_eq!(input.device_name().as_deref(), Some("Microphone"));
    assert_eq!(input.devices(), ["Microphone"]);

    input.require(&tasks, None);
    run_due(&tasks);
    assert_eq!(inputs.open_count(), 0);
    assert_eq!(input.device_name(), None);
    assert_eq!(input.snapshot(HISTORY), AudioSnapshot::silence());
}

/// A device another app holds is opened again each interval, until it is freed.
#[test]
fn a_device_that_failed_to_open_is_opened_at_the_next_check() {
    let (tasks, now) = tasks();
    let inputs = FakeInputs::plugged(&["Microphone"]);
    lock(&inputs.held).push("Microphone".into());
    let mut input = AudioInput::of_inputs(inputs.clone(), None);
    input.require(&tasks, Some(HISTORY));
    run_due(&tasks);
    assert!(input.problem().is_some());
    assert_eq!(input.device_name(), None);

    lock(&inputs.held).clear();
    *lock(&now) += DEVICE_CHECK_INTERVAL;
    run_due(&tasks);
    assert!(input.problem().is_none());
    assert_eq!(inputs.open_count(), 1);
}

/// An unplugged device is opened again once it is back; one still open is never reopened.
#[test]
fn a_lost_device_is_opened_again() {
    let (tasks, now) = tasks();
    let inputs = FakeInputs::plugged(&["Microphone"]);
    let mut input = AudioInput::of_inputs(inputs.clone(), None);
    input.require(&tasks, Some(HISTORY));
    run_due(&tasks);
    *lock(&now) += DEVICE_CHECK_INTERVAL;
    run_due(&tasks);
    assert_eq!(inputs.opening_count(), 1, "kept open");

    inputs.lost.store(true, Ordering::SeqCst);
    *lock(&now) += DEVICE_CHECK_INTERVAL;
    run_due(&tasks);
    assert_eq!((inputs.opening_count(), inputs.open_count()), (2, 1));
    assert_eq!(input.device_name().as_deref(), Some("Microphone"));
}

/// Another device wanted closes the one open and opens it at once.
#[test]
fn another_device_wanted_replaces_the_open_one() {
    let (tasks, _now) = tasks();
    let inputs = FakeInputs::plugged(&["Microphone", "Mixer"]);
    let mut input = AudioInput::of_inputs(inputs.clone(), None);
    input.require(&tasks, Some(HISTORY));
    run_due(&tasks);
    input.set_wanted(&tasks, &AudioInputChoice::Named("Mixer".into()));
    run_due(&tasks);
    assert_eq!(inputs.open_count(), 1);
    assert_eq!(input.device_name().as_deref(), Some("Mixer"));
}

/// A mono device feeds both channels; a device of more channels its first two.
#[test]
fn a_device_s_channels_are_laid_on_left_and_right() {
    let mono = AudioSnapshot::laid_out(vec![vec![1.0, 2.0]], 4);
    assert_eq!(mono.channels, [vec![1.0, 2.0], vec![1.0, 2.0]]);
    let four = AudioSnapshot::laid_out((1..=4).map(|channel| vec![channel as f32]).collect(), 4);
    assert_eq!(four.channels, [vec![1.0], vec![2.0]]);
    assert_eq!(four.sample_rate_in_hertz, 4.0);
}

/// The snapshot is the last history of the device open, its samples in order.
#[test]
fn the_snapshot_holds_the_last_samples() {
    let (tasks, _now) = tasks();
    let mut input = AudioInput::stand_in();
    input.require(&tasks, Some(Duration::from_millis(1)));
    run_due(&tasks);
    input.push_samples(&[0.1, 0.2, 0.3, 0.4]);
    let snapshot = input.snapshot(Duration::from_secs_f64(2.0 / 48_000.0));
    assert_eq!(snapshot.channels, [vec![0.1, 0.3], vec![0.2, 0.4]]);
    assert_eq!(snapshot.sample_rate_in_hertz, 48_000.0);
}
