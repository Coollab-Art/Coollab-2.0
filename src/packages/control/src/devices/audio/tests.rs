use super::*;
use crate::devices::test_support::{run_due, tasks};
use std::sync::atomic::{AtomicBool, AtomicUsize};

/// The channels of every fake device.
const CHANNEL_COUNT: usize = 2;

/// Input devices a test plugs, unplugs and makes fail, counting the captures opened and those
/// still open.
#[derive(Default)]
struct FakeInputs {
    names: Mutex<Vec<String>>,
    /// The devices that fail to open: another app holding them.
    held: Mutex<Vec<String>>,
    times_opened: AtomicUsize,
    open_now: Arc<AtomicUsize>,
    /// Shared with every capture opened: a test sets it to unplug the device, opening clears it.
    lost: Arc<AtomicBool>,
}

struct FakeCapture {
    ring: Ring,
    name: String,
    open_now: Arc<AtomicUsize>,
    lost: Arc<AtomicBool>,
}

impl Drop for FakeCapture {
    fn drop(&mut self) {
        self.open_now.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Inputs for FakeInputs {
    fn listed(&self) -> Result<Vec<AudioInputDevice>> {
        Ok(lock(&self.names)
            .iter()
            .map(|name| fake_device(name))
            .collect())
    }

    fn open(&self, choice: &AudioInputChoice, history: Duration) -> Result<Box<dyn Capture>> {
        let names = lock(&self.names);
        let name = match choice {
            AudioInputChoice::Default => names.first().ok_or_else(|| user_error!("no device"))?,
            AudioInputChoice::Device(wanted) => {
                wanted.find_among(names.iter().map(|name| (fake_device(name), name)))?
            }
        };
        if lock(&self.held).contains(name) {
            return Err(user_error!("'{name}' is held by another app"));
        }
        self.times_opened.fetch_add(1, Ordering::SeqCst);
        self.open_now.fetch_add(1, Ordering::SeqCst);
        self.lost.store(false, Ordering::SeqCst);
        Ok(Box::new(FakeCapture {
            ring: Ring::new(CHANNEL_COUNT, 4, history),
            name: name.clone(),
            open_now: self.open_now.clone(),
            lost: self.lost.clone(),
        }))
    }

    fn push_samples(&self, _samples: &[f32]) {}
}

impl Capture for FakeCapture {
    fn ring(&self) -> Ring {
        self.ring.clone()
    }
}

impl DeviceStream for FakeCapture {
    fn device_name(&self) -> &str {
        &self.name
    }

    fn problem(&self) -> Option<Error> {
        (self.lost.load(Ordering::SeqCst)).then(|| user_error!("'{}' was unplugged", self.name))
    }

    fn log_events(&mut self) {}
}

impl FakeInputs {
    fn plugged(names: &[&str]) -> Arc<Self> {
        let inputs = Arc::new(Self::default());
        *lock(&inputs.names) = names.iter().map(|name| name.to_string()).collect();
        inputs
    }

    fn times_opened(&self) -> usize {
        self.times_opened.load(Ordering::SeqCst)
    }

    fn open_now(&self) -> usize {
        self.open_now.load(Ordering::SeqCst)
    }
}

/// The device a [`FakeInputs`] lists for `name`.
fn fake_device(name: &str) -> AudioInputDevice {
    AudioInputDevice {
        id: Some(format!("fake:{name}")),
        name: name.to_owned(),
    }
}

/// An input of `inputs`, counting how often it wakes the app.
fn input_of(inputs: Arc<FakeInputs>) -> (AudioInput, Arc<AtomicUsize>) {
    let wakes = Arc::new(AtomicUsize::new(0));
    let wake = {
        let wakes = wakes.clone();
        Arc::new(move || {
            wakes.fetch_add(1, Ordering::SeqCst);
        })
    };
    (AudioInput::of_inputs(inputs, wake), wakes)
}

const HISTORY: Duration = Duration::from_secs(1);

#[test]
fn the_device_is_open_only_while_kept_open() {
    let (tasks, _now) = tasks();
    let inputs = FakeInputs::plugged(&["Microphone"]);
    let (mut input, wakes) = input_of(inputs.clone());
    input.set_device_listing(true);
    run_due(&tasks);
    assert_eq!(inputs.open_now(), 0, "nothing reads the audio");

    input.keep_open(&tasks, Some(HISTORY));
    run_due(&tasks);
    assert_eq!(inputs.open_now(), 1);
    assert_eq!(input.device_name().as_deref(), Some("Microphone"));
    assert_eq!(input.devices(), [fake_device("Microphone")]);
    assert!(
        wakes.load(Ordering::SeqCst) > 0,
        "the app shows the device opened"
    );

    input.keep_open(&tasks, None);
    run_due(&tasks);
    assert_eq!(inputs.open_now(), 0);
    assert_eq!(input.device_name(), None);
    assert_eq!(input.snapshot(HISTORY), AudioSnapshot::silence());
}

/// The devices are listed only while someone looks at them.
#[test]
fn the_devices_are_listed_only_while_asked_for() {
    let (tasks, now) = tasks();
    let inputs = FakeInputs::plugged(&["Microphone"]);
    let (mut input, _wakes) = input_of(inputs);
    input.keep_open(&tasks, Some(HISTORY));
    run_due(&tasks);
    assert!(input.devices().is_empty());

    input.set_device_listing(true);
    *lock(&now) += DEVICE_CHECK_INTERVAL;
    run_due(&tasks);
    assert_eq!(input.devices(), [fake_device("Microphone")]);
}

/// A device another app holds is opened again each interval, until it is freed.
#[test]
fn a_device_that_failed_to_open_is_opened_at_the_next_check() {
    let (tasks, now) = tasks();
    let inputs = FakeInputs::plugged(&["Microphone"]);
    lock(&inputs.held).push("Microphone".into());
    let (mut input, _wakes) = input_of(inputs.clone());
    input.keep_open(&tasks, Some(HISTORY));
    run_due(&tasks);
    assert!(input.problem().is_some());
    assert_eq!(input.device_name(), None);

    lock(&inputs.held).clear();
    *lock(&now) += DEVICE_CHECK_INTERVAL;
    run_due(&tasks);
    assert!(input.problem().is_none());
    assert_eq!(inputs.open_now(), 1);
}

/// A capture that stopped - its device unplugged - is opened again; one still capturing is never
/// reopened.
#[test]
fn a_stopped_device_is_opened_again() {
    let (tasks, now) = tasks();
    let inputs = FakeInputs::plugged(&["Microphone"]);
    let (mut input, _wakes) = input_of(inputs.clone());
    input.keep_open(&tasks, Some(HISTORY));
    run_due(&tasks);
    *lock(&now) += DEVICE_CHECK_INTERVAL;
    run_due(&tasks);
    assert_eq!(inputs.times_opened(), 1, "kept open");

    inputs.lost.store(true, Ordering::SeqCst);
    *lock(&now) += DEVICE_CHECK_INTERVAL;
    run_due(&tasks);
    assert_eq!((inputs.times_opened(), inputs.open_now()), (2, 1));
    assert_eq!(input.device_name().as_deref(), Some("Microphone"));
    *lock(&now) += DEVICE_CHECK_INTERVAL;
    run_due(&tasks);
    assert!(input.problem().is_none(), "capturing again");
}

/// Another device wanted closes the one open and opens it at once.
#[test]
fn another_device_wanted_replaces_the_open_one() {
    let (tasks, _now) = tasks();
    let inputs = FakeInputs::plugged(&["Microphone", "Mixer"]);
    let (mut input, _wakes) = input_of(inputs.clone());
    input.keep_open(&tasks, Some(HISTORY));
    run_due(&tasks);
    input.set_wanted(&tasks, &AudioInputChoice::Device(fake_device("Mixer")));
    run_due(&tasks);
    assert_eq!(inputs.open_now(), 1);
    assert_eq!(input.device_name().as_deref(), Some("Mixer"));
}

fn device(id: Option<&str>, name: &str) -> AudioInputDevice {
    AudioInputDevice {
        id: id.map(str::to_owned),
        name: name.to_owned(),
    }
}

/// Two identical microphones: each found by its id, whatever its name, and by its name only when
/// no device has its id - a choice saved before ids were, or its device's id changed.
#[test]
fn a_device_is_found_by_its_id_else_by_its_name() {
    let plugged = [
        (device(Some("usb:1"), "Microphone"), 1),
        (device(Some("usb:2"), "Microphone"), 2),
    ];
    let second = device(Some("usb:2"), "Microphone");
    assert_eq!(second.find_among(plugged.clone()).unwrap(), 2);
    let renamed = device(Some("usb:2"), "USB Microphone");
    assert_eq!(renamed.find_among(plugged.clone()).unwrap(), 2);
    let saved_by_name = device(None, "Microphone");
    assert_eq!(saved_by_name.find_among(plugged.clone()).unwrap(), 1);
    let id_gone = device(Some("usb:3"), "Microphone");
    assert_eq!(id_gone.find_among(plugged).unwrap(), 1);
}

/// Plugged in under neither its id nor its name: an error the user can act on.
#[test]
fn a_device_plugged_in_under_neither_its_id_nor_its_name_is_missing() {
    let plugged = [(device(Some("usb:1"), "Microphone"), ())];
    let error = device(Some("usb:2"), "Mixer")
        .find_among(plugged)
        .unwrap_err();
    assert_eq!(error.kind(), utils::ErrorKind::User);
}

/// The snapshot is the last history of the device open, its samples in order.
#[test]
fn the_snapshot_holds_the_last_samples() {
    let (tasks, _now) = tasks();
    let mut input = AudioInput::stand_in(Arc::new(|| {}));
    input.keep_open(&tasks, Some(Duration::from_millis(1)));
    run_due(&tasks);
    input.push_samples(&[0.1, 0.2, 0.3, 0.4]);
    let rate = f64::from(SILENT_SAMPLE_RATE_IN_HERTZ);
    let snapshot = input.snapshot(Duration::from_secs_f64(2.0 / rate));
    assert_eq!(snapshot.channels, [vec![0.1, 0.3], vec![0.2, 0.4]]);
    assert_eq!(snapshot.sample_rate_in_hertz, rate);
}
