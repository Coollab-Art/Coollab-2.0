use iced::widget::{checkbox, column, row, text, text_input};
use iced::Element;
use variables::prelude::*;

#[derive(Debug, Clone)]
pub enum Message {
    SetFloat { id: String, value: String },
    SetInt { id: String, value: String },
    SetBool { id: String, value: bool },
    SetColor { id: String, hex: String },
    CycleEnum { id: String },
    SetVec2Component { id: String, component: usize, value: String },
    SetVec4Component { id: String, component: usize, value: String },
}

pub fn handle_message(message: Message) {
    match message {
        Message::SetFloat { id, value } => {
            let Ok(value) = value.parse::<f32>() else { return };
            with_variable::<Float>(&id, |float| float.data.0 = value);
        }
        Message::SetInt { id, value } => {
            let Ok(value) = value.parse::<i32>() else { return };
            with_variable::<Int>(&id, |int| int.data.0 = value);
        }
        Message::SetBool { id, value } => {
            with_variable::<Bool>(&id, |boolean| boolean.data.0 = value as u32);
        }
        Message::SetColor { id, hex } => {
            if hex.len() != 7 || !hex.starts_with('#') {
                return;
            }
            let Ok(r) = u8::from_str_radix(&hex[1..3], 16) else { return };
            let Ok(g) = u8::from_str_radix(&hex[3..5], 16) else { return };
            let Ok(b) = u8::from_str_radix(&hex[5..7], 16) else { return };
            with_variable::<Color>(&id, |color| {
                color.data.r = r as f32 / 255.0;
                color.data.g = g as f32 / 255.0;
                color.data.b = b as f32 / 255.0;
            });
        }
        Message::CycleEnum { id } => {
            let Some(runtime) = crate::RUNTIME.get() else { return };
            let mut runtime = runtime.lock().unwrap_or_else(|e| e.into_inner());
            let Some(variable) = runtime.blackboard_mut().get_mut(&id) else { return };
            let Some(enum_var) = variable.content.as_any_mut().downcast_mut::<Enum>() else {
                return;
            };
            let count = enum_var.metadata.possible_values.len();
            if count > 0 {
                enum_var.data.0 = (enum_var.data.0 + 1) % count;
            }
            drop(enum_var);
            runtime.blackboard_mut().bump_version(&id);
        }
        Message::SetVec2Component { id, component, value } => {
            let Ok(value) = value.parse::<f32>() else { return };
            with_variable::<Vec2>(&id, |vec2| {
                match component {
                    0 => vec2.data.0.x = value,
                    1 => vec2.data.0.y = value,
                    _ => {}
                }
            });
        }
        Message::SetVec4Component { id, component, value } => {
            let Ok(value) = value.parse::<f32>() else { return };
            with_variable::<Vec4>(&id, |vec4| {
                match component {
                    0 => vec4.data.0.x = value,
                    1 => vec4.data.0.y = value,
                    2 => vec4.data.0.z = value,
                    3 => vec4.data.0.w = value,
                    _ => {}
                }
            });
        }
    }
}

pub fn view() -> Element<'static, crate::Message> {
    let Some(runtime) = crate::RUNTIME.get() else {
        return text("Waiting for runtime...").size(12).into();
    };
    let runtime = runtime.lock().unwrap_or_else(|e| e.into_inner());

    let mut variables: Vec<(&String, &Variable)> = runtime
        .blackboard()
        .iter()
        .filter(|(id, _)| !id.starts_with("/Coollab/"))
        .collect();
    variables.sort_by_key(|(id, _)| (*id).clone());

    if variables.is_empty() {
        return text("No variables").size(12).into();
    }

    let elements: Vec<Element<crate::Message>> = variables
        .into_iter()
        .map(|(id, variable)| render_variable(id, variable))
        .collect();

    column(elements).spacing(4).padding(4).into()
}

fn render_variable(id: &str, variable: &Variable) -> Element<'static, crate::Message> {
    let content = &*variable.content;
    let name = variable.name.clone();
    let id_owned = id.to_owned();

    if let Some(float) = content.as_any().downcast_ref::<Float>() {
        let value = format!("{:.4}", float.data.0);
        let id_clone = id_owned.clone();
        return row![
            text(name).size(12).width(100),
            text_input("", &value)
                .size(12)
                .width(80)
                .on_input(move |v| crate::Message::BlackboardMessage(Message::SetFloat {
                    id: id_clone.clone(),
                    value: v,
                })),
        ]
        .spacing(8)
        .into();
    }

    if let Some(int) = content.as_any().downcast_ref::<Int>() {
        let value = int.data.0.to_string();
        let id_clone = id_owned.clone();
        return row![
            text(name).size(12).width(100),
            text_input("", &value)
                .size(12)
                .width(80)
                .on_input(move |v| crate::Message::BlackboardMessage(Message::SetInt {
                    id: id_clone.clone(),
                    value: v,
                })),
        ]
        .spacing(8)
        .into();
    }

    if let Some(boolean) = content.as_any().downcast_ref::<Bool>() {
        let checked = boolean.data.0 != 0;
        let id_clone = id_owned.clone();
        return row![
            text(name).size(12).width(100),
            checkbox(checked).on_toggle(move |v| crate::Message::BlackboardMessage(
                Message::SetBool {
                    id: id_clone.clone(),
                    value: v,
                }
            )),
        ]
        .spacing(8)
        .into();
    }

    if let Some(color) = content.as_any().downcast_ref::<Color>() {
        let hex = format!(
            "#{:02x}{:02x}{:02x}",
            (color.data.r.clamp(0.0, 1.0) * 255.0) as u8,
            (color.data.g.clamp(0.0, 1.0) * 255.0) as u8,
            (color.data.b.clamp(0.0, 1.0) * 255.0) as u8,
        );
        let id_clone = id_owned.clone();
        return row![
            text(name).size(12).width(100),
            text_input("", &hex)
                .size(12)
                .width(80)
                .on_input(move |v| crate::Message::BlackboardMessage(Message::SetColor {
                    id: id_clone.clone(),
                    hex: v,
                })),
        ]
        .spacing(8)
        .into();
    }

    // Fallback for unsupported types
    row![
        text(name).size(12).width(100),
        text("(unsupported)").size(12),
    ]
    .spacing(8)
    .into()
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
