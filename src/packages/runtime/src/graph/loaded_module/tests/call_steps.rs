//! Each call counts its own steps, which index its states' pasts
//! (`SimulationState::call_steps`).

use super::carry_over::switching;
use super::*;

/// A call steps only when a step pulls it: a scene the switcher hides keeps
/// its states' past in its own steps, and finds it as it left it when shown
/// again.
#[test]
fn a_scene_the_switcher_hides_does_not_step() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(switching([red(), green()], 0)).unwrap();
    let mut blackboard = Blackboard::default();
    for active in [0, 0, 0, 1, 1] {
        set_int(&mut blackboard, "active", active);
        step(&mut runtime, &mut simulation, &mut blackboard);
    }
    let state = &simulation.state;
    let mut scene_steps: Vec<u64> = state
        .call_steps
        .keys()
        .filter(|path| !path.is_entry())
        .map(|path| state.steps_of(path))
        .collect();
    scene_steps.sort_unstable();
    assert_eq!(scene_steps, [2, 3]);
    assert_eq!(state.steps_of(&CallPath::entry()), 5);
}
