use compiler::nodeslib::NodesLibrary;
use iced::widget::{button, column, container, row, scrollable, text};
use iced::{Element, Length};

pub fn view(library: &NodesLibrary, selected_tab: usize) -> Element<'static, crate::Message> {
    if library.tabs.is_empty() {
        return text("No nodes loaded yet...").size(14).into();
    }

    // Tab bar
    let tab_buttons: Vec<Element<crate::Message>> = library
        .tabs
        .iter()
        .enumerate()
        .map(|(index, tab)| {
            let is_selected = index == selected_tab;
            button(text(tab.name.clone()).size(13))
                .on_press(crate::Message::TabSelected(index))
                .style(if is_selected {
                    button::primary
                } else {
                    button::secondary
                })
                .into()
        })
        .collect();

    // Categories for selected tab
    let categories: Element<crate::Message> = if let Some(tab) = library.tabs.get(selected_tab) {
        let tab_name = tab.name.clone();
        let category_elements: Vec<Element<crate::Message>> = tab
            .categories
            .iter()
            .map(|category| view_category(&tab_name, category))
            .collect();
        scrollable(
            row(category_elements).spacing(8).wrap(),
        )
        .height(Length::Fill)
        .into()
    } else {
        text("").into()
    };

    let tab_row = scrollable(row(tab_buttons).spacing(4))
        .direction(scrollable::Direction::Horizontal(scrollable::Scrollbar::default()));

    column![tab_row, categories]
        .spacing(4)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn view_category(
    tab_name: &str,
    category: &compiler::nodeslib::Category,
) -> Element<'static, crate::Message> {
    let category_name = category.name.clone();
    let tab_name = tab_name.to_owned();

    let node_buttons: Vec<Element<crate::Message>> = category
        .nodes
        .iter()
        .map(|node| {
            let content = node.content.clone();
            let node_name = node.name.clone();
            let node_path = format!("{tab_name}/{category_name}/{node_name}");
            button(text(node.name.clone()).size(11))
                .on_press(crate::Message::NodeSelected {
                    content,
                    node_path,
                    node_name,
                })
                .style(button::secondary)
                .into()
        })
        .collect();

    container(
        column![
            text(category.name.clone()).size(13),
            row(node_buttons).spacing(4).wrap(),
        ]
        .spacing(4),
    )
    .padding(8)
    .into()
}

pub fn select_node(
    messages: &mut Vec<crate::LogMessage>,
    node_content: &str,
    node_path: &str,
    node_name: &str,
) {
    let Some(runtime) = crate::RUNTIME.get() else {
        return;
    };

    let nodes_base = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default())
        .join("../editor/res/Nodes");
    let node_folder = nodes_base
        .join(node_path)
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or(nodes_base.clone());
    let editor_res =
        std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default())
            .join("../editor/res");
    let fallback_image = editor_res.join("test_image.png");

    // TODO: currently compile_isf takes a Fn callback that sets variables on the blackboard,
    // which requires locking during compilation. This will be fixed soon once compile_isf
    // returns VariableDescs instead of setting variables directly. For now, lock before compile_isf
    // and use RefCell for interior mutability (the Fn callback can't capture &mut).
    let runtime = runtime.lock().unwrap_or_else(|e| e.into_inner());
    let runtime = std::cell::RefCell::new(runtime);

    match compiler::compile_isf::compile_isf(
        &node_folder,
        node_content,
        node_name,
        &fallback_image,
        |id, variable| {
            runtime.borrow_mut().blackboard_mut().set(id, variable);
        },
    ) {
        Ok((graph_desc, output_node_id)) => {
            if let Err(error) = runtime
                .borrow_mut()
                .set_runtime_graph(&graph_desc, output_node_id)
            {
                messages.push(crate::LogMessage {
                    level: crate::LogLevel::Error,
                    short_message: format!("Failed to set runtime graph: {error}"),
                    details: String::new(),
                });
            }
        }
        Err(error) => {
            messages.push(crate::LogMessage {
                level: crate::LogLevel::Error,
                short_message: format!("Invalid node \"{node_name}\""),
                details: error.to_string(),
            });
        }
    }
}
