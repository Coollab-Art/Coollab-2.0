// See `MIDI Controller Support.md`
use dioxus::prelude::*;
use runtime::midi::{MidiAction, MidiEventId};

/// Displays MIDI status, learn indicator, and active mappings.
#[component]
pub fn MidiSettings() -> Element {
    let mut refresh_trigger = use_signal(|| 0u64);

    // Fast UI refresh (learn state, mapping list)
    use_future(move || async move {
        loop {
            let next = refresh_trigger.peek().wrapping_add(1);
            refresh_trigger.set(next);
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    });
    let _ = refresh_trigger();

    let (port_count, mappings) = crate::MIDI_MANAGER
        .get()
        .and_then(|midi| midi.try_lock().ok())
        .map(|midi| {
            let count = midi.port_count();
            let maps: Vec<(MidiEventId, String)> = midi
                .mappings()
                .iter()
                .map(|(id, action)| (id.clone(), format_mapping(id, action)))
                .collect();
            (count, maps)
        })
        .unwrap_or((0, Vec::new()));

    let is_learning = crate::MIDI_LEARN
        .get()
        .and_then(|learn| learn.try_lock().ok())
        .map(|learn| learn.active)
        .unwrap_or(false);

    rsx! {
        div {
            style: "padding: 4px; font-size: 12px;",

            // Header with port count and learn toggle
            div {
                style: "display: flex; align-items: center; gap: 8px; margin-bottom: 4px;",
                span { "MIDI: {port_count} port(s)" }
                {
                    let button_style = if is_learning {
                        "padding: 2px 8px; font-size: 11px; cursor: pointer; background: #664400; color: #ffaa00; border: 1px solid #ffaa00; border-radius: 3px;"
                    } else {
                        "padding: 2px 8px; font-size: 11px; cursor: pointer; background: #2a2a2a; color: #888; border: 1px solid #555; border-radius: 3px;"
                    };
                    rsx! {
                        button {
                            style: "{button_style}",
                            onclick: move |_| {
                                if let Some(learn_arc) = crate::MIDI_LEARN.get() {
                                    let mut learn = learn_arc.lock().unwrap_or_else(|e| e.into_inner());
                                    learn.toggle();
                                }
                            },
                            if is_learning { "Stop learning" } else { "Learn MIDI mapping" }
                        }
                    }
                }
            }

            // Active mappings
            if !mappings.is_empty() {
                div {
                    style: "margin-top: 4px;",
                    span { style: "color: #888;", "Mappings:" }
                    for (event_id, label) in mappings {
                        div {
                            style: "display: flex; align-items: center; justify-content: space-between; \
                                    padding: 2px 0; border-bottom: 1px solid #333;",
                            span { style: "font-size: 11px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;",
                                "{label}"
                            }
                            button {
                                style: "padding: 0 4px; font-size: 10px; cursor: pointer; color: #888;",
                                onclick: move |_| {
                                    if let Some(midi_arc) = crate::MIDI_MANAGER.get() {
                                        let mut midi = midi_arc.lock().unwrap_or_else(|e| e.into_inner());
                                        midi.remove_mapping(&event_id);
                                    }
                                },
                                "X"
                            }
                        }
                    }
                }
            }
        }
    }
}

fn format_mapping(event_id: &MidiEventId, action: &MidiAction) -> String {
    let source = match event_id {
        MidiEventId::NoteOn {
            note_id, channel, ..
        } => format!("Note {note_id} ch{channel}"),
        MidiEventId::NoteOff {
            note_id, channel, ..
        } => format!("NoteOff {note_id} ch{channel}"),
        MidiEventId::ProgramChange {
            program_id,
            channel,
            ..
        } => {
            format!("Prog {program_id} ch{channel}")
        }
        MidiEventId::ControlChange {
            control_id,
            channel,
            ..
        } => {
            format!("CC {control_id} ch{channel}")
        }
        MidiEventId::PitchBend { channel, .. } => format!("PitchBend ch{channel}"),
    };

    let target = match action {
        MidiAction::SetValue { variable_id, .. } => format!("set {variable_id}"),
        MidiAction::MapContinuous { variable_id } => format!("map {variable_id}"),
    };

    format!("{source} -> {target}")
}
