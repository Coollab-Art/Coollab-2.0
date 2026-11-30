//! A fork of a simulation (`Simulation::fork`) holds its state as the last
//! step left it, and steps apart from it.

use super::carry_over::{path_of_call_site, placing};
use super::*;

#[test]
fn a_fork_holds_the_state_and_steps_apart_from_its_original() {
    let executable = placing(&[1], 0);
    let path = path_of_call_site(&executable, 1);
    let mut runtime = Runtime::new_headless().unwrap();
    let mut original = runtime.instantiate(executable).unwrap();
    for _ in 0..3 {
        step(&mut runtime, &mut original);
    }
    let mut fork = original.fork();
    assert_eq!(fork.state.step_count, 3);
    assert_eq!(fork.state.steps_of(&path), original.state.steps_of(&path));
    let newest_key = |simulation: &Simulation| {
        (simulation.state.states.history(&path, StateId(7)))
            .and_then(|history| history.newest())
            .map(|entry| entry.value.key)
    };
    assert!(newest_key(&fork).is_some());
    assert_eq!(newest_key(&fork), newest_key(&original));
    render_at(&mut runtime, &fork, size());

    step(&mut runtime, &mut fork);
    assert_eq!(fork.state.step_count, 4);
    assert_eq!(original.state.step_count, 3);
    step(&mut runtime, &mut original);
    assert_eq!(original.state.step_count, 4);
}
