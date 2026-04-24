use dioxus::prelude::*;
use runtime::AudioDeviceInfo;
use std::time::Duration;

/// Displays the current audio input device and lets the user select a different one.
#[component]
pub fn AudioSettings() -> Element {
    let mut dropdown_open = use_signal(|| false);

    // Periodically refresh so the displayed device name stays current
    let mut tick = use_signal(|| 0u64);
    use_future(move || async move {
        loop {
            let next = tick.peek().wrapping_add(1);
            tick.set(next);
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
    let _ = tick();

    let runtime = crate::RUNTIME.get();
    let Some(runtime) = runtime else {
        return rsx! {};
    };

    let current_device_name = {
        let rt = runtime.lock().unwrap_or_else(|e| e.into_inner());
        rt.audio_device_name()
            .unwrap_or_else(|| "No device".to_owned())
    };

    let devices = runtime::Runtime::list_audio_devices();
    let is_open = *dropdown_open.read();

    rsx! {
        div {
            style: "padding: 4px 8px; font-size: 12px; display: flex; align-items: center; gap: 8px; position: relative;",

            span {
                style: "color: #888; white-space: nowrap;",
                "Audio:"
            }

            // Current device button (opens dropdown)
            div {
                style: "flex: 1; padding: 2px 8px; background: #2a2a2a; border: 1px solid #444; border-radius: 3px; cursor: pointer; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: #ccc;",
                onclick: move |_| dropdown_open.set(!is_open),
                "{current_device_name}"
            }

            // Dropdown menu
            if is_open {
                div {
                    style: "position: absolute; bottom: 100%; left: 0; right: 0; background: #2a2a2a; border: 1px solid #555; border-radius: 3px; max-height: 200px; overflow-y: auto; z-index: 100; box-shadow: 0 -2px 8px rgba(0,0,0,0.5);",

                    if devices.is_empty() {
                        div {
                            style: "padding: 6px 8px; color: #888; font-style: italic;",
                            "No audio input devices found"
                        }
                    }

                    for device in devices {
                        {device_option(device, &current_device_name, dropdown_open)}
                    }
                }
            }
        }
    }
}

fn device_option(
    device: AudioDeviceInfo,
    current_device_name: &str,
    mut dropdown_open: Signal<bool>,
) -> Element {
    let is_selected = device.name == current_device_name;
    let name_display = device.name.clone();
    let bg = if is_selected {
        "background: #3a3a5a;"
    } else {
        ""
    };

    rsx! {
        div {
            class: "hover:bg-gray-700",
            style: "padding: 6px 8px; cursor: pointer; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; color: #ccc; {bg}",
            onclick: move |_| {
                if let Some(runtime) = crate::RUNTIME.get() {
                    let mut rt = runtime.lock().unwrap_or_else(|e| e.into_inner());
                    rt.set_audio_device(&device);
                }
                dropdown_open.set(false);
            },
            "{name_display}"
        }
    }
}
