// See `50-Blackboard UI.md`
// TODO(Variables) the whole variable system needs rethinking - the Runtime should be agnostic
// of variable storage so it can be reused in MapGyver/Chataigne
use dioxus::prelude::*;
use std::time::Duration;
use variables::prelude::*;

/// Displays and lets users edit the variables exposed by the current ISF shader.
#[component]
pub fn Blackboard() -> Element {
    // HACK(UI) force re-render every frame so we always read fresh data from the runtime.
    // This is a temporary workaround until the variable system is redesigned.
    let mut frame = use_signal(|| 0u64);
    use_future(move || async move {
        loop {
            let next = *frame.peek() + 1;
            frame.set(next);
            tokio::time::sleep(Duration::from_millis(16)).await;
        }
    });
    let _ = frame();

    let blackboard = crate::BLACKBOARD.get();
    let Some(blackboard) = blackboard else {
        return rsx! {
            p { "Waiting for runtime..." }
        };
    };
    let blackboard = blackboard.lock().unwrap_or_else(|e| e.into_inner());

    let mut variables: Vec<(&VariableId, &NamedVariable)> = blackboard.iter().collect();
    variables.sort_by_key(|(id, _)| id.0.clone());

    if variables.is_empty() {
        return rsx! {
            p { style: "color: gray; font-size: 12px; padding: 4px;", "No variables" }
        };
    }

    rsx! {
        div { style: "display: flex; flex-direction: column; gap: 4px; padding: 4px; font-size: 13px;",
            for (id , named_var) in variables {
                {render_variable(id, &named_var.name, &named_var.variable)}
            }
        }
    }
}

fn render_variable(id: &VariableId, name: &str, variable: &Variable) -> Element {
    let id_owned = id.clone();

    // MIDI learn mode: check state
    let (learn_active, is_target, is_mapped, trigger_opacity) = crate::MIDI_LEARN
        .get()
        .and_then(|learn_arc| learn_arc.try_lock().ok())
        .map(|learn| {
            let target = learn.active && learn.is_target(&id_owned);
            let opacity = if learn.active {
                learn.trigger_opacity(&id_owned)
            } else {
                0.0
            };
            let mapped = crate::MIDI_MANAGER
                .get()
                .and_then(|m| m.try_lock().ok())
                .map(|m| m.has_mapping_for_variable(&id_owned))
                .unwrap_or(false);
            (learn.active, target, mapped, opacity)
        })
        .unwrap_or((false, false, false, 0.0));

    let learn_style = if is_target {
        "outline: 2px solid #ffaa00; outline-offset: 1px;".to_string()
    } else if trigger_opacity > 0.0 {
        format!("outline: 2px solid rgba(74, 158, 255, {trigger_opacity:.2}); outline-offset: 1px;")
    } else if learn_active && is_mapped {
        "outline: 2px solid #10ac84; outline-offset: 1px;".to_string()
    } else if learn_active {
        "outline: 1px dashed #555; outline-offset: 1px;".to_string()
    } else {
        String::new()
    };

    let widget = render_variable_widget(&id_owned, name, variable);

    rsx! {
        div {
            style: "position: relative; {learn_style}",
            onclick: {
                let id_owned = id_owned.clone();
                move |_| {
                    if !learn_active {
                        return;
                    }
                    if let Some(learn_arc) = crate::MIDI_LEARN.get() {
                        let mut learn = learn_arc.lock().unwrap_or_else(|e| e.into_inner());
                        learn
                            .set_target(crate::midi_mappings::LearnTarget {
                                variable_id: id_owned.clone(),
                                value_to_set: None,
                            });
                    }
                }
            },
            {widget}
        }
    }
}

fn render_variable_widget(id: &VariableId, name: &str, variable: &Variable) -> Element {
    let id_owned = id.clone();

    match variable {
        ValueWithMetadata::Float(data, _) => {
            let value = data.0;
            rsx! {
                div { style: "display: flex; align-items: center; gap: 8px;",
                    span { style: "width: 100px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;",
                        "{name}"
                    }
                    input {
                        r#type: "text",
                        style: "width: 80px; padding: 2px 4px;",
                        value: format!("{value:.4}"),
                        oninput: move |event| set_float(&id_owned, &event.value()),
                    }
                }
            }
        }
        ValueWithMetadata::Int(data, _) => {
            let value = data.0;
            rsx! {
                div { style: "display: flex; align-items: center; gap: 8px;",
                    span { style: "width: 100px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;",
                        "{name}"
                    }
                    input {
                        r#type: "text",
                        style: "width: 80px; padding: 2px 4px;",
                        value: "{value}",
                        oninput: move |event| set_int(&id_owned, &event.value()),
                    }
                }
            }
        }
        ValueWithMetadata::Bool(data, _) => {
            let checked = data.0;
            rsx! {
                div { style: "display: flex; align-items: center; gap: 8px;",
                    span { style: "width: 100px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;",
                        "{name}"
                    }
                    input {
                        r#type: "checkbox",
                        checked,
                        oninput: move |event| set_bool(&id_owned, &event.value()),
                    }
                }
            }
        }
        ValueWithMetadata::Color(data, _) => {
            let hex = format!(
                "#{:02x}{:02x}{:02x}",
                (data.r.clamp(0.0, 1.0) * 255.0) as u8,
                (data.g.clamp(0.0, 1.0) * 255.0) as u8,
                (data.b.clamp(0.0, 1.0) * 255.0) as u8,
            );
            let swatch_style =
                format!("width: 24px; height: 24px; background: {hex}; border: 1px solid gray;");
            rsx! {
                div { style: "display: flex; align-items: center; gap: 8px;",
                    span { style: "width: 100px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;",
                        "{name}"
                    }
                    div { style: "{swatch_style}" }
                    input {
                        r#type: "text",
                        style: "width: 80px; padding: 2px 4px;",
                        value: "{hex}",
                        oninput: move |event| set_color(&id_owned, &event.value()),
                    }
                }
            }
        }
        ValueWithMetadata::Enum(data, meta) => {
            let label = data.as_str(meta);
            rsx! {
                div { style: "display: flex; align-items: center; gap: 8px;",
                    span { style: "width: 100px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;",
                        "{name}"
                    }
                    // Cycle through options on click
                    div {
                        style: "padding: 2px 8px; border: 1px solid gray; cursor: pointer; user-select: none;",
                        onclick: move |_| {
                            let id = id_owned.clone();
                            cycle_enum(&id);
                        },
                        "{label}"
                    }
                }
            }
        }
        ValueWithMetadata::Vec2(data, _) => {
            let x = data.0.x;
            let y = data.0.y;
            let id_x = id_owned.clone();
            rsx! {
                div { style: "display: flex; flex-direction: column; gap: 2px;",
                    span { style: "overflow: hidden; text-overflow: ellipsis; white-space: nowrap;",
                        "{name}"
                    }
                    div { style: "display: flex; align-items: center; gap: 4px; padding-left: 8px;",
                        span { style: "width: 12px; font-size: 11px;", "x" }
                        input {
                            r#type: "text",
                            style: "width: 80px; padding: 2px 4px;",
                            value: format!("{x:.4}"),
                            oninput: move |event| set_vec2_component(&id_x, 0, &event.value()),
                        }
                    }
                    div { style: "display: flex; align-items: center; gap: 4px; padding-left: 8px;",
                        span { style: "width: 12px; font-size: 11px;", "y" }
                        input {
                            r#type: "text",
                            style: "width: 80px; padding: 2px 4px;",
                            value: format!("{y:.4}"),
                            oninput: move |event| set_vec2_component(&id_owned, 1, &event.value()),
                        }
                    }
                }
            }
        }
        ValueWithMetadata::Vec4(data, _) => {
            let components = [data.0.x, data.0.y, data.0.z, data.0.w];
            let labels = ["x", "y", "z", "w"];
            rsx! {
                div { style: "display: flex; flex-direction: column; gap: 2px;",
                    span { style: "overflow: hidden; text-overflow: ellipsis; white-space: nowrap;",
                        "{name}"
                    }
                    for i in 0..4 {
                        {
                            let id_clone = id_owned.clone();
                            let value = components[i];
                            rsx! {
                                div { style: "display: flex; align-items: center; gap: 4px; padding-left: 8px;",
                                    span { style: "width: 12px; font-size: 11px;", "{labels[i]}" }
                                    input {
                                        r#type: "text",
                                        style: "width: 80px; padding: 2px 4px;",
                                        value: format!("{value:.4}"),
                                        oninput: move |event| set_vec4_component(&id_clone, i, &event.value()),
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        ValueWithMetadata::Event(_, _) => {
            rsx! {
                div { style: "display: flex; align-items: center; gap: 8px; color: gray;",
                    span { style: "width: 100px;", "{name}" }
                    span { "(event)" }
                }
            }
        }
        ValueWithMetadata::Date(data, _) => {
            let v = data.0;
            rsx! {
                div { style: "display: flex; align-items: center; gap: 8px; color: gray;",
                    span { style: "width: 100px;", "{name}" }
                    span { "{v.x:.0}-{v.y:.0}-{v.z:.0} {v.w:.0}s" }
                }
            }
        }
        ValueWithMetadata::Time(data, metadata) => {
            let time = data.time_in_seconds_f64();
            let delta = data.delta_time_in_seconds_f64();
            let paused = metadata.is_paused;
            let speed = metadata.speed;
            let pause_label = if paused { "Play" } else { "Pause" };
            let id_pause = id_owned.clone();
            rsx! {
                div { style: "display: flex; flex-direction: column; gap: 2px;",
                    span { style: "overflow: hidden; text-overflow: ellipsis; white-space: nowrap;",
                        "{name}"
                    }
                    div { style: "display: flex; align-items: center; gap: 8px; padding-left: 8px;",
                        span { style: "font-size: 11px; color: gray;", "t={time:.3} dt={delta:.4}" }
                    }
                    div { style: "display: flex; align-items: center; gap: 8px; padding-left: 8px;",
                        div {
                            style: "padding: 2px 8px; border: 1px solid gray; cursor: pointer; user-select: none;",
                            onclick: move |_| toggle_time_pause(&id_pause),
                            "{pause_label}"
                        }
                        span { style: "font-size: 11px;", "speed:" }
                        input {
                            r#type: "text",
                            style: "width: 50px; padding: 2px 4px;",
                            value: format!("{speed:.2}"),
                            oninput: move |event| set_time_speed(&id_owned, &event.value()),
                        }
                    }
                }
            }
        }
        ValueWithMetadata::FrameIndex(data, _) => {
            let frame = data.frame_index();
            rsx! {
                div { style: "display: flex; align-items: center; gap: 8px; color: gray;",
                    span { style: "width: 100px;", "{name}" }
                    span { "{frame}" }
                }
            }
        }
    }
}

fn set_float(id: &VariableId, value: &str) {
    let Ok(value) = value.parse::<f32>() else {
        return;
    };
    let Some(blackboard) = crate::BLACKBOARD.get() else {
        return;
    };
    let mut blackboard = blackboard.lock().unwrap_or_else(|e| e.into_inner());
    let Some(named_var) = blackboard.get_mut(id) else {
        return;
    };
    if let ValueWithMetadata::Float(data, _) = &mut named_var.variable {
        data.0 = value;
    }
}

fn set_int(id: &VariableId, value: &str) {
    let Ok(value) = value.parse::<i32>() else {
        return;
    };
    let Some(blackboard) = crate::BLACKBOARD.get() else {
        return;
    };
    let mut blackboard = blackboard.lock().unwrap_or_else(|e| e.into_inner());
    let Some(named_var) = blackboard.get_mut(id) else {
        return;
    };
    if let ValueWithMetadata::Int(data, _) = &mut named_var.variable {
        data.0 = value;
    }
}

fn set_bool(id: &VariableId, value: &str) {
    let new_val = value == "true";
    let Some(blackboard) = crate::BLACKBOARD.get() else {
        return;
    };
    let mut blackboard = blackboard.lock().unwrap_or_else(|e| e.into_inner());
    let Some(named_var) = blackboard.get_mut(id) else {
        return;
    };
    if let ValueWithMetadata::Bool(data, _) = &mut named_var.variable {
        data.0 = new_val;
    }
}

fn set_color(id: &VariableId, hex: &str) {
    if hex.len() != 7 || !hex.starts_with('#') {
        return;
    }
    let Ok(r) = u8::from_str_radix(&hex[1..3], 16) else {
        return;
    };
    let Ok(g) = u8::from_str_radix(&hex[3..5], 16) else {
        return;
    };
    let Ok(b) = u8::from_str_radix(&hex[5..7], 16) else {
        return;
    };
    let Some(blackboard) = crate::BLACKBOARD.get() else {
        return;
    };
    let mut blackboard = blackboard.lock().unwrap_or_else(|e| e.into_inner());
    let Some(named_var) = blackboard.get_mut(id) else {
        return;
    };
    if let ValueWithMetadata::Color(data, _) = &mut named_var.variable {
        data.r = r as f32 / 255.0;
        data.g = g as f32 / 255.0;
        data.b = b as f32 / 255.0;
    }
}

fn cycle_enum(id: &VariableId) {
    let Some(blackboard) = crate::BLACKBOARD.get() else {
        return;
    };
    let mut blackboard = blackboard.lock().unwrap_or_else(|e| e.into_inner());
    let Some(named_var) = blackboard.get_mut(id) else {
        return;
    };
    if let ValueWithMetadata::Enum(data, meta) = &mut named_var.variable {
        data.cycle(meta);
    }
}

fn set_vec2_component(id: &VariableId, component: usize, value: &str) {
    let Ok(value) = value.parse::<f32>() else {
        return;
    };
    let Some(blackboard) = crate::BLACKBOARD.get() else {
        return;
    };
    let mut blackboard = blackboard.lock().unwrap_or_else(|e| e.into_inner());
    let Some(named_var) = blackboard.get_mut(id) else {
        return;
    };
    if let ValueWithMetadata::Vec2(data, _) = &mut named_var.variable {
        match component {
            0 => data.0.x = value,
            1 => data.0.y = value,
            _ => {}
        }
    }
}

fn set_vec4_component(id: &VariableId, component: usize, value: &str) {
    let Ok(value) = value.parse::<f32>() else {
        return;
    };
    let Some(blackboard) = crate::BLACKBOARD.get() else {
        return;
    };
    let mut blackboard = blackboard.lock().unwrap_or_else(|e| e.into_inner());
    let Some(named_var) = blackboard.get_mut(id) else {
        return;
    };
    if let ValueWithMetadata::Vec4(data, _) = &mut named_var.variable {
        match component {
            0 => data.0.x = value,
            1 => data.0.y = value,
            2 => data.0.z = value,
            3 => data.0.w = value,
            _ => {}
        }
    }
}

fn toggle_time_pause(id: &VariableId) {
    let Some(blackboard) = crate::BLACKBOARD.get() else {
        return;
    };
    let mut blackboard = blackboard.lock().unwrap_or_else(|e| e.into_inner());
    let Some(named_var) = blackboard.get_mut(id) else {
        return;
    };
    if let ValueWithMetadata::Time(_, metadata) = &mut named_var.variable {
        metadata.is_paused = !metadata.is_paused;
    }
}

fn set_time_speed(id: &VariableId, value: &str) {
    let Ok(speed) = value.parse::<f32>() else {
        return;
    };
    let Some(blackboard) = crate::BLACKBOARD.get() else {
        return;
    };
    let mut blackboard = blackboard.lock().unwrap_or_else(|e| e.into_inner());
    let Some(named_var) = blackboard.get_mut(id) else {
        return;
    };
    if let ValueWithMetadata::Time(_, metadata) = &mut named_var.variable {
        metadata.speed = speed;
    }
}
