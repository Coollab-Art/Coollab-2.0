// See `Blackboard UI.md`
// TODO: the whole variable system needs rethinking — the Runtime should be agnostic
// of variable storage so it can be reused in MapGyver/Chataigne
// TODO: Blitz doesn't support <input type="range">, <input type="color">, or <select>.
// We use text inputs and clickable divs as workarounds. Revisit when Blitz adds support.

use dioxus_native::prelude::*;
use std::time::Duration;
use variables::prelude::*;

/// Displays and lets users edit the variables exposed by the current ISF shader.
#[component]
pub fn Blackboard() -> Element {
    // HACK: force re-render every frame so we always read fresh data from the runtime.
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

    let mut variables: Vec<(&VariableId, &Variable)> = blackboard.iter().collect();
    variables.sort_by_key(|(id, _)| id.0.clone());

    if variables.is_empty() {
        return rsx! {
            p { style: "color: gray; font-size: 12px; padding: 4px;", "No variables" }
        };
    }

    rsx! {
        div { style: "display: flex; flex-direction: column; gap: 4px; padding: 4px; font-size: 13px;",
            for (id , variable) in variables {
                {render_variable(id, variable)}
            }
        }
    }
}

fn render_variable(id: &VariableId, variable: &Variable) -> Element {
    let name = &variable.name;
    let id_owned = id.clone();

    if let VariableData::Float(float) = &variable.data {
        let value = float.0;
        return rsx! {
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
        };
    }

    if let VariableData::Int(int) = &variable.data {
        let value = int.0;
        return rsx! {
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
        };
    }

    if let VariableData::Bool(boolean) = &variable.data {
        let checked = boolean.0;
        return rsx! {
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
        };
    }

    if let VariableData::Color(color) = &variable.data {
        let hex = format!(
            "#{:02x}{:02x}{:02x}",
            (color.r.clamp(0.0, 1.0) * 255.0) as u8,
            (color.g.clamp(0.0, 1.0) * 255.0) as u8,
            (color.b.clamp(0.0, 1.0) * 255.0) as u8,
        );
        let swatch_style =
            format!("width: 24px; height: 24px; background: {hex}; border: 1px solid gray;");
        return rsx! {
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
        };
    }

    if let VariableData::Enum(enum_data) = &variable.data {
        let label = enum_data.as_str();
        return rsx! {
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
        };
    }

    if let VariableData::Vec2(vec2) = &variable.data {
        let x = vec2.0.x;
        let y = vec2.0.y;
        let id_x = id_owned.clone();
        return rsx! {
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
        };
    }

    if let VariableData::Vec4(vec4) = &variable.data {
        let components = [vec4.0.x, vec4.0.y, vec4.0.z, vec4.0.w];
        let labels = ["x", "y", "z", "w"];
        return rsx! {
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
        };
    }

    // Fallback for unknown types
    rsx! {
        div { style: "display: flex; align-items: center; gap: 8px; color: gray;",
            span { style: "width: 100px;", "{name}" }
            span { "(unsupported type)" }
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
    let Some(variable) = blackboard.get_mut(id) else {
        return;
    };
    if let VariableData::Float(float) = &mut variable.data {
        float.0 = value;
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
    let Some(variable) = blackboard.get_mut(id) else {
        return;
    };
    if let VariableData::Int(int) = &mut variable.data {
        int.0 = value;
    }
}

fn set_bool(id: &VariableId, value: &str) {
    let new_val = value == "true";
    let Some(blackboard) = crate::BLACKBOARD.get() else {
        return;
    };
    let mut blackboard = blackboard.lock().unwrap_or_else(|e| e.into_inner());
    let Some(variable) = blackboard.get_mut(id) else {
        return;
    };
    if let VariableData::Bool(boolean) = &mut variable.data {
        boolean.0 = new_val;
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
    let Some(variable) = blackboard.get_mut(id) else {
        return;
    };
    if let VariableData::Color(color) = &mut variable.data {
        color.r = r as f32 / 255.0;
        color.g = g as f32 / 255.0;
        color.b = b as f32 / 255.0;
    }
}

fn cycle_enum(id: &VariableId) {
    let Some(blackboard) = crate::BLACKBOARD.get() else {
        return;
    };
    let mut blackboard = blackboard.lock().unwrap_or_else(|e| e.into_inner());
    let Some(variable) = blackboard.get_mut(id) else {
        return;
    };
    if let VariableData::Enum(enum_data) = &mut variable.data {
        enum_data.cycle();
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
    let Some(variable) = blackboard.get_mut(id) else {
        return;
    };
    if let VariableData::Vec2(vec2) = &mut variable.data {
        match component {
            0 => vec2.0.x = value,
            1 => vec2.0.y = value,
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
    let Some(variable) = blackboard.get_mut(id) else {
        return;
    };
    if let VariableData::Vec4(vec4) = &mut variable.data {
        match component {
            0 => vec4.0.x = value,
            1 => vec4.0.y = value,
            2 => vec4.0.z = value,
            3 => vec4.0.w = value,
            _ => {}
        }
    }
}
