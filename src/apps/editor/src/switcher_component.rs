use crate::midi_mappings::LearnTarget;
use crate::nodes_menu::{CompiledNode, NodesMenu};
use crate::switcher_state::SwitcherState;
use dioxus::prelude::*;
use variables::prelude::*;

const CARD_SIZE: f64 = 80.0;
const CARD_GAP: f64 = 4.0;

const COLORS: &[&str] = &[
    "#4a9eff", "#ff9f43", "#ee5a24", "#10ac84", "#6c5ce7", "#fd79a8", "#00cec9", "#e17055",
];

#[component]
pub fn SwitcherWidget(switcher_state: Signal<SwitcherState>) -> Element {
    let mut popup_open = use_signal(|| false);
    let mut hovered = use_signal(|| false);

    // Force periodic re-render so MIDI learn highlights (fade effect, active scene) stay up to date.
    let mut frame = use_signal(|| 0u64);
    use_future(move || async move {
        loop {
            let next = *frame.peek() + 1;
            frame.set(next);
            tokio::time::sleep(std::time::Duration::from_millis(16)).await;
        }
    });
    let _ = frame();

    // Read the active scene index from the blackboard.
    // Uses try_lock() to avoid blocking the UI if the render thread holds the lock.
    let active_index = {
        let state = switcher_state.read();
        let blackboard_arc = crate::BLACKBOARD.get();
        blackboard_arc
            .and_then(|arc| {
                let bb = arc.try_lock().ok()?;
                if let Some(NamedVariable {
                    variable: Variable::Int(data, _),
                    ..
                }) = bb.get(&state.active_subgraph_variable_id)
                {
                    let len = state.scenes.len() as i32;
                    if len > 0 {
                        Some(data.0.rem_euclid(len) as usize)
                    } else {
                        None
                    }
                } else {
                    None
                }
            })
            .unwrap_or(0)
    };

    let scene_count = switcher_state.read().scenes.len();

    rsx! {
        div {
            style: "display: flex; flex-direction: column; gap: 4px;",
            onmouseenter: move |_| hovered.set(true),
            onmouseleave: move |_| hovered.set(false),

            // Scene cards row
            div {
                style: "display: flex; gap: {CARD_GAP}px; align-items: center;",

                for index in 0..scene_count {
                    SceneCard {
                        index,
                        active_index,
                        switcher_state,
                    }
                }

                // "+" button (always visible when empty, on hover otherwise)
                if scene_count == 0 || hovered() || popup_open() {
                    div {
                        style: "width: {CARD_SIZE}px; height: {CARD_SIZE}px; display: flex; align-items: center; justify-content: center; \
                                background: #2a2a2a; border: 2px dashed #555; border-radius: 4px; cursor: pointer; font-size: 24px; color: #888; \
                                transition: border-color 0.15s, color 0.15s;",
                        onmouseenter: move |event: MouseEvent| {
                            event.stop_propagation();
                        },
                        onclick: move |_| {
                            popup_open.set(!popup_open());
                        },
                        "+"
                    }
                }
            }

            // Popup with NodesMenu
            if popup_open() {
                div {
                    style: "position: absolute; top: {CARD_SIZE + 8.0}px; left: 0; z-index: 100; \
                            background: #1a1a1a; border: 1px solid #555; border-radius: 4px; \
                            max-height: 400px; width: 600px; overflow: auto; box-shadow: 0 4px 12px rgba(0,0,0,0.5);",
                    // Click inside the popup should not close it
                    onclick: move |event: MouseEvent| {
                        event.stop_propagation();
                    },
                    NodesMenu {
                        on_node_selected: {
                            let mut switcher_state = switcher_state;
                            let mut popup_open = popup_open;
                            EventHandler::new(move |compiled: CompiledNode| {
                                let new_scene_index = {
                                    let mut state = switcher_state.write();
                                    let node_path = compiled.node_path.clone();
                                    state.add_scene(compiled.name, compiled.node_path, compiled.graph_desc, compiled.variables);
                                    // Update global scene paths for project save
                                    if let Some(paths_arc) = crate::SCENE_PATHS.get() {
                                        if let Ok(mut paths) = paths_arc.try_lock() {
                                            paths.push(node_path);
                                        }
                                    }
                                    state.scenes.len() - 1
                                };
                                // Rebuild and apply
                                let state = switcher_state.read();
                                let runtime = crate::RUNTIME.get().unwrap().clone();
                                let blackboard = crate::BLACKBOARD.get().unwrap().clone();
                                if let Err(error) = state.apply_to_runtime(&runtime, &blackboard) {
                                    // TODO report error to messages
                                    tracing::error!("Failed to apply switcher state: {error}");
                                }
                                // Make the newly added scene the active one
                                {
                                    let mut bb = blackboard.lock().unwrap_or_else(|e| e.into_inner());
                                    if let Some(NamedVariable {
                                        variable: Variable::Int(data, _),
                                        ..
                                    }) = bb.get_mut(&state.active_subgraph_variable_id)
                                    {
                                        data.0 = new_scene_index as i32;
                                    }
                                }
                                popup_open.set(false);
                            })
                        },
                    }
                }
            }
        }
    }
}

#[component]
fn SceneCard(
    index: usize,
    active_index: usize,
    switcher_state: Signal<SwitcherState>,
) -> Element {
    let is_active = index == active_index;
    let color = COLORS[index % COLORS.len()];
    let name = switcher_state.read().scenes[index].name.clone();

    let border = if is_active {
        "border: 2px solid #fff;"
    } else {
        "border: 2px solid #444;"
    };

    // MIDI learn mode: check if active and if this scene is the current target or already mapped
    let (learn_active, is_target, is_mapped, trigger_opacity) = crate::MIDI_LEARN
        .get()
        .and_then(|learn_arc| learn_arc.try_lock().ok())
        .map(|learn| {
            let var_id = &switcher_state.read().active_subgraph_variable_id;
            let target = learn.active && learn.is_target(var_id);
            let opacity = if learn.active { learn.trigger_opacity(var_id) } else { 0.0 };
            let mapped = crate::MIDI_MANAGER
                .get()
                .and_then(|m| m.try_lock().ok())
                .map(|m| m.has_mapping_for_variable(var_id))
                .unwrap_or(false);
            (learn.active, target, mapped, opacity)
        })
        .unwrap_or((false, false, false, 0.0));

    let learn_style = if is_target {
        "outline: 2px solid #ffaa00; outline-offset: 2px;".to_string()
    } else if trigger_opacity > 0.0 {
        format!("outline: 2px solid rgba(74, 158, 255, {trigger_opacity:.2}); outline-offset: 2px;")
    } else if learn_active && is_mapped {
        "outline: 2px solid #10ac84; outline-offset: 2px;".to_string()
    } else if learn_active {
        "outline: 2px dashed #555; outline-offset: 2px;".to_string()
    } else {
        String::new()
    };

    rsx! {
        div {
            style: "width: {CARD_SIZE}px; height: {CARD_SIZE}px; display: flex; align-items: end; justify-content: center; \
                    background: {color}33; {border} border-radius: 4px; cursor: pointer; \
                    font-size: 11px; color: #ddd; padding: 4px; text-align: center; overflow: hidden; \
                    user-select: none; {learn_style}",
            onclick: move |_| {
                // In learn mode: set this scene as the learn target
                if learn_active {
                    let state = switcher_state.read();
                    if let Some(learn_arc) = crate::MIDI_LEARN.get() {
                        let mut learn = learn_arc.lock().unwrap_or_else(|e| e.into_inner());
                        learn.set_target(LearnTarget {
                            variable_id: state.active_subgraph_variable_id.clone(),
                            value_to_set: Some(VariableData::Int(IntData(index as i32))),
                        });
                    }
                    return;
                }

                // Normal mode: switch to this scene
                let state = switcher_state.read();
                if let Some(blackboard_arc) = crate::BLACKBOARD.get() {
                    let mut bb = blackboard_arc.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(NamedVariable {
                        variable: Variable::Int(data, _),
                        ..
                    }) = bb.get_mut(&state.active_subgraph_variable_id)
                    {
                        data.0 = index as i32;
                    }
                }
            },
            "{name}"
        }
    }
}
