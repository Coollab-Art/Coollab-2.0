use super::*;
use crate::devices::EventQueue;
use std::sync::atomic::{AtomicUsize, Ordering};
use tasks::{Budget, Config};
use web_time::Instant;

/// Ports a test plugs and unplugs, counting its listings, the connections opened and those still
/// open.
#[derive(Default)]
struct FakePorts {
    names: Mutex<Vec<String>>,
    /// The ports another app holds: opening them fails.
    held: Mutex<Vec<String>>,
    listing_count: AtomicUsize,
    opening_count: AtomicUsize,
    open_count: Arc<AtomicUsize>,
}

/// Counted open until dropped, as a midir connection closes on drop.
struct FakeConnection(Arc<AtomicUsize>);

impl Drop for FakeConnection {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Ports for FakePorts {
    type Connection = FakeConnection;

    fn names(&self) -> Result<Vec<String>> {
        self.listing_count.fetch_add(1, Ordering::SeqCst);
        Ok(lock(&self.names).clone())
    }

    fn open_others(
        &self,
        opened: &[String],
        _events: &Events,
    ) -> Result<(Opened<FakeConnection>, Unopened)> {
        let mut unclaimed = opened.to_vec();
        let (mut connections, mut unopened) = (Vec::new(), Vec::new());
        for name in lock(&self.names).iter() {
            if let Some(index) = unclaimed.iter().position(|opened| opened == name) {
                unclaimed.swap_remove(index);
            } else if lock(&self.held).contains(name) {
                unopened.push((name.clone(), user_error!("'{name}' is held by another app")));
            } else {
                self.opening_count.fetch_add(1, Ordering::SeqCst);
                self.open_count.fetch_add(1, Ordering::SeqCst);
                connections.push((name.clone(), FakeConnection(self.open_count.clone())));
            }
        }
        Ok((connections, unopened))
    }
}

impl FakePorts {
    fn plugged(names: &[&str]) -> Arc<Self> {
        let ports = Arc::new(Self::default());
        *lock(&ports.names) = names.iter().map(|name| name.to_string()).collect();
        ports
    }

    fn listing_count(&self) -> usize {
        self.listing_count.load(Ordering::SeqCst)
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

fn events() -> Events {
    Arc::new(EventQueue {
        events: Mutex::default(),
        wake: Box::new(|| {}),
    })
}

#[test]
fn the_ports_are_listed_each_interval_and_opened_when_plugged_in() {
    let (tasks, now) = tasks();
    let ports = FakePorts::plugged(&["nanoKONTROL2"]);
    let midi = MidiPorts::watch_ports(&tasks, ports.clone(), events());
    run_due(&tasks);
    assert_eq!((ports.listing_count(), ports.open_count()), (1, 1));
    assert_eq!(midi.connected(), [DeviceName("nanoKONTROL2".into())]);

    *lock(&now) += PORT_CHECK_INTERVAL / 2;
    run_due(&tasks);
    assert_eq!(ports.listing_count(), 1);

    *lock(&now) += PORT_CHECK_INTERVAL;
    run_due(&tasks);
    // The same ports: their connections kept.
    assert_eq!((ports.listing_count(), ports.opening_count()), (2, 1));

    lock(&ports.names).push("Twister".into());
    *lock(&now) += PORT_CHECK_INTERVAL;
    run_due(&tasks);
    // The new one opened, the other kept.
    assert_eq!((ports.listing_count(), ports.opening_count()), (3, 2));
    assert_eq!(ports.open_count(), 2);
    assert_eq!(midi.connected().len(), 2);

    lock(&ports.names).retain(|name| name == "Twister");
    *lock(&now) += PORT_CHECK_INTERVAL;
    run_due(&tasks);
    // The unplugged one closed.
    assert_eq!((ports.opening_count(), ports.open_count()), (2, 1));
    assert_eq!(midi.connected(), [DeviceName("Twister".into())]);
}

/// A port another app holds is opened again at each listing, until it is freed; the others stay
/// open meanwhile, and only those it opened are connected, the one it could not listed with why.
#[test]
fn a_port_that_failed_to_open_is_opened_at_the_next_listing() {
    let (tasks, now) = tasks();
    let ports = FakePorts::plugged(&["nanoKONTROL2", "Twister"]);
    lock(&ports.held).push("Twister".into());
    let midi = MidiPorts::watch_ports(&tasks, ports.clone(), events());
    run_due(&tasks);
    assert_eq!(midi.connected(), [DeviceName("nanoKONTROL2".into())]);
    let unopened: Vec<DeviceName> = (midi.unopened().into_iter())
        .map(|port| port.device)
        .collect();
    assert_eq!(unopened, [DeviceName("Twister".into())]);
    assert!(midi.problem().is_some());

    lock(&ports.held).clear();
    *lock(&now) += PORT_CHECK_INTERVAL;
    run_due(&tasks);
    assert_eq!(midi.connected().len(), 2);
    assert!(midi.unopened().is_empty());
    assert!(midi.problem().is_none());
    // The one opened at first was kept.
    assert_eq!((ports.opening_count(), ports.open_count()), (2, 2));
}

#[test]
fn the_connections_close_once_the_ports_are_dropped() {
    let (tasks, _now) = tasks();
    let ports = FakePorts::plugged(&["nanoKONTROL2", "Twister"]);
    let midi = MidiPorts::watch_ports(&tasks, ports.clone(), events());
    run_due(&tasks);
    assert_eq!(ports.open_count(), 2);
    drop(midi);
    run_due(&tasks);
    assert_eq!(ports.open_count(), 0);
}
