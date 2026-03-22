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

    let runtime = crate::RUNTIME.get();
    let Some(runtime) = runtime else {
        return rsx! { p { "Waiting for runtime..." } };
    };
    let runtime = runtime.lock().unwrap_or_else(|e| e.into_inner());

    // Collect user variables, skip system /Coollab/ variables
    let mut variables: Vec<(&String, &Variable)> = runtime
        .blackboard()
        .iter()
        .filter(|(id, _)| !id.starts_with("/Coollab/"))
        .collect();
    variables.sort_by_key(|(id, _)| id.clone());

    if variables.is_empty() {
        return rsx! { p { style: "color: gray; font-size: 12px; padding: 4px;", "No variables" } };
    }

    rsx! {
        div { style: "display: flex; flex-direction: column; gap: 4px; padding: 4px; font-size: 13px;",
            for (id, variable) in variables {
                {render_variable(id, variable)}
            }
        }
    }
}

fn render_variable(id: &str, variable: &Variable) -> Element {
    let content = &*variable.content;
    let name = &variable.name;
    let id_owned = id.to_owned();

    if let Some(float) = content.as_any().downcast_ref::<Float>() {
        let value = float.data.0;
        return rsx! {
            div { style: "display: flex; align-items: center; gap: 8px;",
                span { style: "width: 100px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;", "{name}" }
                input {
                    r#type: "text",
                    style: "width: 80px; padding: 2px 4px;",
                    value: format!("{value:.4}"),
                    oninput: move |event| set_float(&id_owned, &event.value()),
                }
            }
        };
    }

    if let Some(int) = content.as_any().downcast_ref::<Int>() {
        let value = int.data.0;
        return rsx! {
            div { style: "display: flex; align-items: center; gap: 8px;",
                span { style: "width: 100px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;", "{name}" }
                input {
                    r#type: "text",
                    style: "width: 80px; padding: 2px 4px;",
                    value: "{value}",
                    oninput: move |event| set_int(&id_owned, &event.value()),
                }
            }
        };
    }

    if let Some(boolean) = content.as_any().downcast_ref::<Bool>() {
        let checked = boolean.data.0 != 0;
        return rsx! {
            div { style: "display: flex; align-items: center; gap: 8px;",
                span { style: "width: 100px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;", "{name}" }
                input {
                    r#type: "checkbox",
                    checked: checked,
                    oninput: move |event| set_bool(&id_owned, &event.value()),
                }
            }
        };
    }

    if let Some(color) = content.as_any().downcast_ref::<Color>() {
        let hex = format!(
            "#{:02x}{:02x}{:02x}",
            (color.data.r.clamp(0.0, 1.0) * 255.0) as u8,
            (color.data.g.clamp(0.0, 1.0) * 255.0) as u8,
            (color.data.b.clamp(0.0, 1.0) * 255.0) as u8,
        );
        let swatch_style = format!(
            "width: 24px; height: 24px; background: {hex}; border: 1px solid gray;"
        );
        return rsx! {
            div { style: "display: flex; align-items: center; gap: 8px;",
                span { style: "width: 100px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;", "{name}" }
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

    if let Some(enum_var) = content.as_any().downcast_ref::<Enum>() {
        let selected = enum_var.data.0;
        let label = enum_var
            .metadata
            .possible_values
            .get(selected)
            .map(|v| v.as_string.as_str())
            .unwrap_or("?");
        return rsx! {
            div { style: "display: flex; align-items: center; gap: 8px;",
                span { style: "width: 100px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;", "{name}" }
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

    if let Some(vec2) = content.as_any().downcast_ref::<Vec2>() {
        let x = vec2.data.0.x;
        let y = vec2.data.0.y;
        let id_x = id_owned.clone();
        return rsx! {
            div { style: "display: flex; flex-direction: column; gap: 2px;",
                span { style: "overflow: hidden; text-overflow: ellipsis; white-space: nowrap;", "{name}" }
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

    if let Some(vec4) = content.as_any().downcast_ref::<Vec4>() {
        let components = [vec4.data.0.x, vec4.data.0.y, vec4.data.0.z, vec4.data.0.w];
        let labels = ["x", "y", "z", "w"];
        return rsx! {
            div { style: "display: flex; flex-direction: column; gap: 2px;",
                span { style: "overflow: hidden; text-overflow: ellipsis; white-space: nowrap;", "{name}" }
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

fn set_float(id: &str, value: &str) {
    let Ok(value) = value.parse::<f32>() else { return };
    with_variable::<Float>(id, |float| float.data.0 = value);
}

fn set_int(id: &str, value: &str) {
    let Ok(value) = value.parse::<i32>() else { return };
    with_variable::<Int>(id, |int| int.data.0 = value);
}

fn set_bool(id: &str, value: &str) {
    let new_val = value == "true";
    with_variable::<Bool>(id, |boolean| boolean.data.0 = new_val as u32);
}

fn set_color(id: &str, hex: &str) {
    if hex.len() != 7 || !hex.starts_with('#') {
        return;
    }
    let Ok(r) = u8::from_str_radix(&hex[1..3], 16) else { return };
    let Ok(g) = u8::from_str_radix(&hex[3..5], 16) else { return };
    let Ok(b) = u8::from_str_radix(&hex[5..7], 16) else { return };
    with_variable::<Color>(id, |color| {
        color.data.r = r as f32 / 255.0;
        color.data.g = g as f32 / 255.0;
        color.data.b = b as f32 / 255.0;
    });
}

fn cycle_enum(id: &str) {
    let Some(runtime) = crate::RUNTIME.get() else { return };
    let mut runtime = runtime.lock().unwrap_or_else(|e| e.into_inner());
    let Some(variable) = runtime.blackboard_mut().get_mut(id) else { return };
    let Some(enum_var) = variable.content.as_any_mut().downcast_mut::<Enum>() else { return };
    let count = enum_var.metadata.possible_values.len();
    if count > 0 {
        enum_var.data.0 = (enum_var.data.0 + 1) % count;
    }
    drop(enum_var);
    runtime.blackboard_mut().bump_version(id);
}

fn set_vec2_component(id: &str, component: usize, value: &str) {
    let Ok(value) = value.parse::<f32>() else { return };
    with_variable::<Vec2>(id, |vec2| {
        match component {
            0 => vec2.data.0.x = value,
            1 => vec2.data.0.y = value,
            _ => {}
        }
    });
}

fn set_vec4_component(id: &str, component: usize, value: &str) {
    let Ok(value) = value.parse::<f32>() else { return };
    with_variable::<Vec4>(id, |vec4| {
        match component {
            0 => vec4.data.0.x = value,
            1 => vec4.data.0.y = value,
            2 => vec4.data.0.z = value,
            3 => vec4.data.0.w = value,
            _ => {}
        }
    });
}

/// Lock the runtime, downcast a variable to `T`, apply `f`, and bump the version.
fn with_variable<T: 'static>(id: &str, f: impl FnOnce(&mut T)) {
    let Some(runtime) = crate::RUNTIME.get() else { return };
    let mut runtime = runtime.lock().unwrap_or_else(|e| e.into_inner());
    let Some(variable) = runtime.blackboard_mut().get_mut(id) else { return };
    let Some(typed) = variable.content.as_any_mut().downcast_mut::<T>() else { return };
    f(typed);
    drop(typed);
    runtime.blackboard_mut().bump_version(id);
}
