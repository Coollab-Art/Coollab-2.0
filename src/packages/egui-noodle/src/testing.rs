//! Input sequences for driving a canvas in an application's tests, with a
//! headless harness such as `egui_kittest`: each is the list of events a real
//! pointer would send, one per frame.

use egui::{Event, Modifiers, PointerButton, Pos2};

/// Press at `from`, move to `to` over a few frames, release there, holding
/// `modifiers` throughout.
pub fn drag(from: Pos2, to: Pos2, button: PointerButton, modifiers: Modifiers) -> Vec<Event> {
    drag_in_steps(from, to, button, modifiers, 5)
}

/// [`drag`], moving to `to` in `steps` moves: a test sending one event a
/// frame drags over that many frames.
pub fn drag_in_steps(
    from: Pos2,
    to: Pos2,
    button: PointerButton,
    modifiers: Modifiers,
    steps: usize,
) -> Vec<Event> {
    drag_through(from, &[to], button, modifiers, steps)
}

/// Press at `from`, move to each of `stops` in turn, in `steps` moves each,
/// release at the last, holding `modifiers` throughout.
pub fn drag_through(
    from: Pos2,
    stops: &[Pos2],
    button: PointerButton,
    modifiers: Modifiers,
    steps: usize,
) -> Vec<Event> {
    let mut events = vec![
        Event::ModifiersChanged(modifiers),
        Event::PointerMoved(from),
        Event::PointerButton {
            pos: from,
            button,
            pressed: true,
            modifiers,
        },
    ];
    let mut at = from;
    for &stop in stops {
        events.extend(
            (1..=steps).map(|step| Event::PointerMoved(at.lerp(stop, step as f32 / steps as f32))),
        );
        at = stop;
    }
    events.extend([
        Event::PointerButton {
            pos: at,
            button,
            pressed: false,
            modifiers,
        },
        Event::ModifiersChanged(Modifiers::NONE),
    ]);
    events
}

pub fn click(at: Pos2, button: PointerButton, modifiers: Modifiers) -> Vec<Event> {
    let mut events = vec![Event::ModifiersChanged(modifiers), Event::PointerMoved(at)];
    events.extend(press_and_release(at, button, modifiers));
    events.push(Event::ModifiersChanged(Modifiers::NONE));
    events
}

/// Two primary clicks, a frame apart each.
pub fn double_click(at: Pos2) -> Vec<Event> {
    let mut events = vec![Event::PointerMoved(at)];
    for _ in 0..2 {
        events.extend(press_and_release(
            at,
            PointerButton::Primary,
            Modifiers::NONE,
        ));
    }
    events
}

fn press_and_release(
    at: Pos2,
    button: PointerButton,
    modifiers: Modifiers,
) -> impl Iterator<Item = Event> {
    [true, false]
        .into_iter()
        .map(move |pressed| Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers,
        })
}
