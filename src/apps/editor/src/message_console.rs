use crate::LogMessage;
use dioxus_native::prelude::*;

#[component]
pub fn MessageConsole() -> Element {
    let messages = use_context::<Signal<Vec<LogMessage>>>();
    let messages = messages.read();

    rsx! {
        div { class: "p-2 text-sm",
            if messages.is_empty() {
                div { class: "opacity-50", "No messages" }
            }
            for (index , message) in messages.iter().enumerate() {
                div {
                    key: "{index}",
                    class: if message.level == crate::LogLevel::Error { "text-red-400 mb-1" } else { "text-yellow-300 mb-1" },
                    span { class: "font-bold", "{message.short_message}" }
                    if !message.details.is_empty() {
                        div { class: "text-xs opacity-70 ml-2", "{message.details}" }
                    }
                }
            }
        }
    }
}
