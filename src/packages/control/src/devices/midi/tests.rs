use super::*;
use crate::devices::EventQueue;
use std::sync::atomic::{AtomicUsize, Ordering};
use tasks::{Budget, Config};
use web_time::Instant;

/// Ports a test plugs and unplugs, counting its listings and the connections still open.
#[derive(Default)]
struct FakePorts {
    names: Mutex<Vec<String>>,
    listings: AtomicUsize,
    open: Arc<AtomicUsize>,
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
        self.listings.fetch_add(1, Ordering::SeqCst);
        Ok(lock(&self.names).clone())
    }

    fn open_all(&self, _events: &Events) -> (Vec<FakeConnection>, Vec<Error>) {
        let count = lock(&self.names).len();
        self.open.fetch_add(count, Ordering::SeqCst);
        let connections = (0..count)
            .map(|_| FakeConnection(self.open.clone()))
            .collect();
        (connections, Vec::new())
    }
}

impl FakePorts {
    fn plugged(names: &[&str]) -> Arc<Self> {
        let ports = Arc::new(Self::default());
        *lock(&ports.names) = names.iter().map(|name| name.to_string()).collect();
        ports
    }

    fn listings(&self) -> usize {
        self.listings.load(Ordering::SeqCst)
    }

    fn open(&self) -> usize {
        self.open.load(Ordering::SeqCst)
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
fn the_ports_are_listed_each_interval_and_opened_when_they_change() {
    let (tasks, now) = tasks();
    let ports = FakePorts::plugged(&["nanoKONTROL2"]);
    let midi = MidiPorts::watch_ports(&tasks, ports.clone(), events());
    run_due(&tasks);
    assert_eq!((ports.listings(), ports.open()), (1, 1));
    assert_eq!(midi.connected(), [DeviceName("nanoKONTROL2".into())]);

    *lock(&now) += PORT_CHECK_INTERVAL / 2;
    run_due(&tasks);
    assert_eq!(ports.listings(), 1);

    *lock(&now) += PORT_CHECK_INTERVAL;
    run_due(&tasks);
    // The same ports: their connections kept.
    assert_eq!((ports.listings(), ports.open()), (2, 1));

    lock(&ports.names).push("Twister".into());
    *lock(&now) += PORT_CHECK_INTERVAL;
    run_due(&tasks);
    // Closed, then all opened again.
    assert_eq!((ports.listings(), ports.open()), (3, 2));
    assert_eq!(midi.connected().len(), 2);
}

#[test]
fn the_connections_close_once_the_ports_are_dropped() {
    let (tasks, _now) = tasks();
    let ports = FakePorts::plugged(&["nanoKONTROL2", "Twister"]);
    let midi = MidiPorts::watch_ports(&tasks, ports.clone(), events());
    run_due(&tasks);
    assert_eq!(ports.open(), 2);
    drop(midi);
    run_due(&tasks);
    assert_eq!(ports.open(), 0);
}
