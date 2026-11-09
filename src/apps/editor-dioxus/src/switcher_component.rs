use crate::midi_mappings::LearnTarget;
use crate::nodes_menu::{CompiledNode, NodeFilter, NodesMenu};
use crate::switcher_state::{LayerState, SwitcherState};
use dioxus::prelude::*;
use variables::prelude::*;

const CARD_SIZE: f64 = 80.0;
const CARD_GAP: f64 = 4.0;

const COLORS: &[&str] = &[
    "#4a9eff", "#ff9f43", "#ee5a24", "#10ac84", "#6c5ce7", "#fd79a8", "#00cec9", "#e17055",
];

/// Which popup is currently open.
#[derive(Clone, Copy, PartialEq)]
#[allow(clippy::enum_variant_names)] // All popup modes happen to be additions; the prefix is part of the meaning
enum PopupMode {
    /// Adding a new scene (shows all nodes).
    AddScene,
    /// Adding a post-process layer to a specific scene.
    AddLayerToScene(usize),
    /// Adding a switcher-level post-process layer.
    AddPostLayer,
}

/// What the right-click context menu is targeting.
#[derive(Clone, Copy, PartialEq)]
enum ContextMenuTarget {
    /// Right-clicked on a scene card.
    Scene(usize),
    /// Right-clicked on a specific layer strip within a scene.
    Layer {
        scene_index: usize,
        layer_index: usize,
    },
    /// Right-clicked on a switcher-level post-process layer.
    PostLayer(usize),
}

#[component]
pub fn SwitcherWidget(switcher_state: Signal<SwitcherState>) -> Element {
    let mut popup_mode = use_signal(|| None::<PopupMode>);
    let mut context_menu = use_signal(|| None::<(ContextMenuTarget, f64, f64)>);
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
                    variable: ValueWithMetadata::Int(data, _),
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
    let post_layer_count = switcher_state.read().post_layers.len();
    let is_hovered = hovered();
    let is_popup_open = popup_mode().is_some();
    let popup_top = CARD_SIZE + 8.0 + if post_layer_count > 0 { 24.0 } else { 0.0 };

    rsx! {
        div {
            style: "display: flex; flex-direction: column; gap: 4px; position: relative;",
            onmouseenter: move |_| hovered.set(true),
            onmouseleave: move |_| hovered.set(false),
            // Close context menu on click anywhere in the switcher
            onclick: move |_| context_menu.set(None),

            // Post-process layers row (shown above scenes if any exist)
            if post_layer_count > 0 {
                div {
                    style: "display: flex; gap: 2px; align-items: center; padding-left: 2px;",
                    for layer_index in 0..post_layer_count {
                        {
                            let layer_name = switcher_state.read().post_layers[layer_index].name.clone();
                            rsx! {
                                div {
                                    style: "background: #6c5ce733; border: 1px solid #6c5ce7; border-radius: 2px; \
                                            padding: 1px 6px; font-size: 9px; color: #ccc; cursor: pointer;",
                                    oncontextmenu: move |event: MouseEvent| {
                                        event.prevent_default();
                                        event.stop_propagation();
                                        context_menu.set(Some((
                                            ContextMenuTarget::PostLayer(layer_index),
                                            event.client_coordinates().x,
                                            event.client_coordinates().y,
                                        )));
                                    },
                                    "{layer_name}"
                                }
                            }
                        }
                    }
                }
            }

            // Scene cards row
            div {
                style: "display: flex; gap: {CARD_GAP}px; align-items: flex-end;",

                for index in 0..scene_count {
                    SceneCard {
                        index,
                        active_index,
                        switcher_state,
                        popup_mode,
                        context_menu,
                    }
                }

                // "+" button to add a new scene (always visible when empty, on hover otherwise)
                if scene_count == 0 || is_hovered || is_popup_open {
                    div {
                        style: "width: {CARD_SIZE}px; height: {CARD_SIZE}px; display: flex; align-items: center; justify-content: center; \
                                background: #2a2a2a; border: 2px dashed #555; border-radius: 4px; cursor: pointer; font-size: 24px; color: #888; \
                                transition: border-color 0.15s, color 0.15s;",
                        onmouseenter: move |event: MouseEvent| {
                            event.stop_propagation();
                        },
                        onclick: move |_| {
                            let current = popup_mode();
                            if current == Some(PopupMode::AddScene) {
                                popup_mode.set(None);
                            } else {
                                popup_mode.set(Some(PopupMode::AddScene));
                            }
                        },
                        "+"
                    }
                }

                // "FX+" button to add a switcher-level post-process layer
                if is_hovered || is_popup_open {
                    div {
                        style: "width: 40px; height: {CARD_SIZE}px; display: flex; align-items: center; justify-content: center; \
                                background: #1a1a2a; border: 2px dashed #6c5ce7; border-radius: 4px; cursor: pointer; font-size: 10px; color: #6c5ce7; \
                                transition: border-color 0.15s, color 0.15s;",
                        onclick: move |_| {
                            let current = popup_mode();
                            if current == Some(PopupMode::AddPostLayer) {
                                popup_mode.set(None);
                            } else {
                                popup_mode.set(Some(PopupMode::AddPostLayer));
                            }
                        },
                        "FX+"
                    }
                }
            }

            // Popup with NodesMenu
            if let Some(mode) = popup_mode() {
                div {
                    style: "position: absolute; top: {popup_top}px; left: 0; z-index: 100; \
                            background: #1a1a1a; border: 1px solid #555; border-radius: 4px; \
                            max-height: 400px; width: 600px; overflow: auto; box-shadow: 0 4px 12px rgba(0,0,0,0.5);",
                    // Click inside the popup should not close it
                    onclick: move |event: MouseEvent| {
                        event.stop_propagation();
                    },
                    NodesMenu {
                        filter: match mode {
                            PopupMode::AddScene => NodeFilter::All,
                            PopupMode::AddLayerToScene(_) => NodeFilter::PostProcessOnly,
                            PopupMode::AddPostLayer => NodeFilter::PostProcessOnly,
                        },
                        on_node_selected: {
                            let mut switcher_state = switcher_state;
                            let mut popup_mode = popup_mode;
                            EventHandler::new(move |compiled: CompiledNode| {
                                match popup_mode() {
                                    Some(PopupMode::AddScene) => {
                                        let new_scene_index = {
                                            let mut state = switcher_state.write();
                                            state.add_scene(compiled.name, compiled.node_path);
                                            sync_scene_paths(&state);
                                            state.scenes.len() - 1
                                        };
                                        apply_and_switch(switcher_state, new_scene_index);
                                    }
                                    Some(PopupMode::AddLayerToScene(scene_index)) => {
                                        {
                                            let mut state = switcher_state.write();
                                            state.add_layer_to_scene(scene_index, LayerState {
                                                name: compiled.name,
                                                node_path: compiled.node_path,
                                            });
                                            sync_scene_paths(&state);
                                        }
                                        apply(switcher_state);
                                    }
                                    Some(PopupMode::AddPostLayer) => {
                                        {
                                            let mut state = switcher_state.write();
                                            state.add_post_layer(LayerState {
                                                name: compiled.name,
                                                node_path: compiled.node_path,
                                            });
                                            sync_scene_paths(&state);
                                        }
                                        apply(switcher_state);
                                    }
                                    None => {}
                                }
                                popup_mode.set(None);
                            })
                        },
                    }
                }
            }

            // Right-click context menu
            if let Some((target, x, y)) = context_menu() {
                ContextMenu {
                    target,
                    x,
                    y,
                    switcher_state,
                    context_menu,
                }
            }
        }
    }
}

#[component]
fn ContextMenu(
    target: ContextMenuTarget,
    x: f64,
    y: f64,
    switcher_state: Signal<SwitcherState>,
    context_menu: Signal<Option<(ContextMenuTarget, f64, f64)>>,
) -> Element {
    let label = match target {
        ContextMenuTarget::Scene(_) => "Remove scene",
        ContextMenuTarget::Layer { .. } => "Remove layer",
        ContextMenuTarget::PostLayer(_) => "Remove effect",
    };

    rsx! {
        div {
            style: "position: fixed; left: {x}px; top: {y}px; z-index: 200; \
                    background: #2a2a2a; border: 1px solid #555; border-radius: 4px; \
                    box-shadow: 0 4px 12px rgba(0,0,0,0.5); min-width: 140px;",
            onclick: move |event: MouseEvent| event.stop_propagation(),
            div {
                style: "padding: 6px 12px; cursor: pointer; font-size: 12px; color: #ddd;",
                onclick: move |event: MouseEvent| {
                    event.stop_propagation();
                    {
                        let mut state = switcher_state.write();
                        match target {
                            ContextMenuTarget::Scene(scene_index) => {
                                state.remove_scene(scene_index);
                            }
                            ContextMenuTarget::Layer { scene_index, layer_index } => {
                                state.remove_layer(scene_index, layer_index);
                            }
                            ContextMenuTarget::PostLayer(layer_index) => {
                                state.remove_post_layer(layer_index);
                            }
                        }
                        sync_scene_paths(&state);
                    }
                    apply(switcher_state);
                    context_menu.set(None);
                },
                "{label}"
            }
        }
    }
}

/// Sync the SCENE_PATHS global from the current switcher state (for project save).
fn sync_scene_paths(switcher_state: &SwitcherState) {
    if let Some(paths_arc) = crate::SCENE_PATHS.get()
        && let Ok(mut saved) = paths_arc.try_lock()
    {
        saved.scenes = switcher_state
            .scenes
            .iter()
            .map(|scene| scene.layers.iter().map(|l| l.node_path.clone()).collect())
            .collect();
        saved.post_layers = switcher_state
            .post_layers
            .iter()
            .map(|l| l.node_path.clone())
            .collect();
    }
}

/// Apply the current switcher state to the runtime (rebuild graph + register variables).
fn apply(switcher_state: Signal<SwitcherState>) {
    let state = switcher_state.read();
    let runtime = crate::RUNTIME.get().unwrap().clone();
    let blackboard = crate::BLACKBOARD.get().unwrap().clone();
    if let Err(error) = state.apply_to_runtime(&runtime, &blackboard) {
        // TODO(Error) report error to messages
        tracing::error!("Failed to apply switcher state: {error}");
    }
}

/// Apply the current switcher state and switch to the given scene index.
fn apply_and_switch(switcher_state: Signal<SwitcherState>, scene_index: usize) {
    apply(switcher_state);
    let state = switcher_state.read();
    let blackboard = crate::BLACKBOARD.get().unwrap().clone();
    let mut bb = blackboard.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(NamedVariable {
        variable: ValueWithMetadata::Int(data, _),
        ..
    }) = bb.get_mut(&state.active_subgraph_variable_id)
    {
        data.0 = scene_index as i32;
    }
}

#[component]
fn SceneCard(
    index: usize,
    active_index: usize,
    switcher_state: Signal<SwitcherState>,
    popup_mode: Signal<Option<PopupMode>>,
    context_menu: Signal<Option<(ContextMenuTarget, f64, f64)>>,
) -> Element {
    let is_active = index == active_index;
    let color = COLORS[index % COLORS.len()];
    let state = switcher_state.read();
    let scene = &state.scenes[index];
    let name = scene.name.clone();
    let layer_count = scene.layers.len();
    let layer_names: Vec<String> = scene
        .layers
        .iter()
        .skip(1)
        .map(|l| l.name.clone())
        .collect();
    drop(state);

    let border = if is_active {
        "border: 2px solid #fff;"
    } else {
        "border: 2px solid #444;"
    };

    let mut card_hovered = use_signal(|| false);

    // MIDI learn mode: check if active and if this scene is the current target or already mapped
    let (learn_active, is_target, is_mapped, trigger_opacity) = crate::MIDI_LEARN
        .get()
        .and_then(|learn_arc| learn_arc.try_lock().ok())
        .map(|learn| {
            let var_id = &switcher_state.read().active_subgraph_variable_id;
            let target = learn.active && learn.is_target(var_id);
            let opacity = if learn.active {
                learn.trigger_opacity(var_id)
            } else {
                0.0
            };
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
            style: "display: flex; flex-direction: column; gap: 2px; position: relative;",
            onmouseenter: move |_| card_hovered.set(true),
            onmouseleave: move |_| card_hovered.set(false),

            // Layer strips above the card (skip first layer, which is the base)
            for (layer_offset, layer_name) in layer_names.iter().enumerate() {
                {
                    let layer_index = layer_offset + 1; // +1 because we skipped the base layer
                    rsx! {
                        div {
                            style: "background: {color}22; border: 1px solid {color}88; border-radius: 2px; \
                                    padding: 1px 4px; font-size: 9px; color: #aaa; text-align: center; \
                                    width: {CARD_SIZE}px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; cursor: pointer;",
                            oncontextmenu: move |event: MouseEvent| {
                                event.prevent_default();
                                event.stop_propagation();
                                context_menu.set(Some((
                                    ContextMenuTarget::Layer { scene_index: index, layer_index },
                                    event.client_coordinates().x,
                                    event.client_coordinates().y,
                                )));
                            },
                            "{layer_name}"
                        }
                    }
                }
            }

            // "+" button to add a layer (always in DOM to avoid layout shifts, hidden when not hovered)
            {
                let fx_opacity = if card_hovered() { "1" } else { "0" };
                let fx_pointer = if card_hovered() { "auto" } else { "none" };
                rsx! { div {
                style: "width: {CARD_SIZE}px; height: 16px; display: flex; align-items: center; justify-content: center; \
                        background: #2a2a2a; border: 1px dashed #555; border-radius: 2px; cursor: pointer; \
                        font-size: 10px; color: #888; \
                        opacity: {fx_opacity}; pointer-events: {fx_pointer};",
                onclick: move |event: MouseEvent| {
                    event.stop_propagation();
                    let current = popup_mode();
                    if current == Some(PopupMode::AddLayerToScene(index)) {
                        popup_mode.set(None);
                    } else {
                        popup_mode.set(Some(PopupMode::AddLayerToScene(index)));
                    }
                },
                "+FX"
            }}}

            // Main card
            div {
                style: "width: {CARD_SIZE}px; height: {CARD_SIZE}px; display: flex; align-items: end; justify-content: center; \
                        background: {color}33; {border} border-radius: 4px; cursor: pointer; \
                        font-size: 11px; color: #ddd; padding: 4px; text-align: center; overflow: hidden; \
                        user-select: none; {learn_style}",
                oncontextmenu: move |event: MouseEvent| {
                    event.prevent_default();
                    event.stop_propagation();
                    context_menu.set(Some((
                        ContextMenuTarget::Scene(index),
                        event.client_coordinates().x,
                        event.client_coordinates().y,
                    )));
                },
                onclick: move |_| {
                    // In learn mode: set this scene as the learn target
                    if learn_active {
                        let state = switcher_state.read();
                        if let Some(learn_arc) = crate::MIDI_LEARN.get() {
                            let mut learn = learn_arc.lock().unwrap_or_else(|e| e.into_inner());
                            learn.set_target(LearnTarget {
                                variable_id: state.active_subgraph_variable_id.clone(),
                                value_to_set: Some(Value::Int(IntData(index as i32))),
                            });
                        }
                        return;
                    }

                    // Normal mode: switch to this scene
                    let state = switcher_state.read();
                    if let Some(blackboard_arc) = crate::BLACKBOARD.get() {
                        let mut bb = blackboard_arc.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(NamedVariable {
                            variable: ValueWithMetadata::Int(data, _),
                            ..
                        }) = bb.get_mut(&state.active_subgraph_variable_id)
                        {
                            data.0 = index as i32;
                        }
                    }
                },
                if layer_count > 1 {
                    div {
                        style: "font-size: 8px; color: #888; position: absolute; top: 4px; right: 4px;",
                        "{layer_count}L"
                    }
                }
                "{name}"
            }
        }
    }
}
