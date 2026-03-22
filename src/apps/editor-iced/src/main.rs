mod blackboard;
mod hot_reload;
mod node_graph;
mod nodes_menu;
mod preview;

use compiler::nodeslib::NodesLibrary;
use iced::widget::{canvas, column, container, pane_grid, scrollable, shader, stack, text};
use iced::{Element, Length, Subscription, Theme};
use runtime::Runtime;
use std::cell::Cell;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Shared Runtime, accessible from anywhere (same pattern as the Dioxus editor).
pub static RUNTIME: OnceLock<Arc<Mutex<Runtime>>> = OnceLock::new();

/// Shared wgpu adapter, created at startup for Runtime initialization inside the Pipeline.
pub static ADAPTER: OnceLock<wgpu::Adapter> = OnceLock::new();

fn main() {
    tracing_subscriber::fmt::init();

    // Create a wgpu adapter upfront so the shader Pipeline can create the Runtime with it.
    // The adapter is GPU-vendor-specific but device-independent, so it's safe to reuse.
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        force_fallback_adapter: false,
        compatible_surface: None,
    }))
    .expect("Failed to find a suitable GPU adapter");
    ADAPTER.set(adapter).ok();

    iced::application(CoollabIced::default, CoollabIced::update, CoollabIced::view)
        .subscription(CoollabIced::subscription)
        .title("Coollab Editor (iced)")
        .theme(|_: &CoollabIced| Theme::Dark)
        .run()
        .expect("Failed to run iced application");
}

/// Identifies what each pane displays.
#[derive(Debug, Clone, Copy)]
enum PaneKind {
    NodesMenu,
    NodeGraph,
    Preview,
    Blackboard,
    MessageConsole,
}

#[derive(Debug, Clone)]
pub enum Message {
    NodeSelected {
        content: String,
        node_path: String,
        node_name: String,
    },
    NodesLibraryUpdated(NodesLibrary),
    TabSelected(usize),
    Tick,
    BlackboardMessage(blackboard::Message),
    NodeGraphMessage(node_graph::Message),
    PaneResized(pane_grid::ResizeEvent),
    PaneDragged(pane_grid::DragEvent),
}

pub struct CoollabIced {
    nodes_library: NodesLibrary,
    messages: Vec<LogMessage>,
    selected_tab: usize,
    panes: pane_grid::State<PaneKind>,
    node_graph: node_graph::NodeGraph,
    last_view: Cell<Instant>,
    frame_time_ms: Cell<f32>,
}

#[derive(Debug, Clone)]
pub struct LogMessage {
    pub level: LogLevel,
    pub short_message: String,
    pub details: String,
}

#[derive(Debug, Clone)]
pub enum LogLevel {
    Error,
    Warning,
}

impl Default for CoollabIced {
    fn default() -> Self {
        // Layout:
        //  ┌──────────┬──────────────┐
        //  │          │  Node Graph  │
        //  │  Nodes   ├──────┬───────┤
        //  │  Menu    │Previe│Blackb.│
        //  │          ├──────┴───────┤
        //  │          │   Console    │
        //  └──────────┴──────────────┘
        let panes = pane_grid::State::with_configuration(pane_grid::Configuration::Split {
            axis: pane_grid::Axis::Vertical,
            ratio: 0.2,
            a: Box::new(pane_grid::Configuration::Pane(PaneKind::NodesMenu)),
            b: Box::new(pane_grid::Configuration::Split {
                axis: pane_grid::Axis::Horizontal,
                ratio: 0.55,
                a: Box::new(pane_grid::Configuration::Pane(PaneKind::NodeGraph)),
                b: Box::new(pane_grid::Configuration::Split {
                    axis: pane_grid::Axis::Horizontal,
                    ratio: 0.7,
                    a: Box::new(pane_grid::Configuration::Split {
                        axis: pane_grid::Axis::Vertical,
                        ratio: 0.5,
                        a: Box::new(pane_grid::Configuration::Pane(PaneKind::Preview)),
                        b: Box::new(pane_grid::Configuration::Pane(PaneKind::Blackboard)),
                    }),
                    b: Box::new(pane_grid::Configuration::Pane(PaneKind::MessageConsole)),
                }),
            }),
        });

        Self {
            nodes_library: NodesLibrary::default(),
            messages: Vec::new(),
            selected_tab: 0,
            panes,
            node_graph: node_graph::NodeGraph::default(),
            last_view: Cell::new(Instant::now()),
            frame_time_ms: Cell::new(0.0),
        }
    }
}

impl CoollabIced {
    fn update(&mut self, message: Message) {
        match message {
            Message::NodeSelected {
                content,
                node_path,
                node_name,
            } => {
                nodes_menu::select_node(
                    &mut self.messages,
                    &content,
                    &node_path,
                    &node_name,
                );
            }
            Message::NodesLibraryUpdated(library) => {
                self.nodes_library = library;
            }
            Message::TabSelected(index) => {
                self.selected_tab = index;
            }
            Message::Tick => {
                // frame_time is measured in view(), not here
            }
            Message::BlackboardMessage(message) => {
                blackboard::handle_message(message);
            }
            Message::NodeGraphMessage(message) => {
                match message {
                    node_graph::Message::NodeMoved { index, position } => {
                        self.node_graph.nodes[index].position = position;
                        self.node_graph.clear_cache();
                    }
                    node_graph::Message::NodeMovedWithPan { index, position, pan_delta } => {
                        self.node_graph.nodes[index].position = position;
                        self.node_graph.translation = self.node_graph.translation + pan_delta / self.node_graph.scaling;
                        self.node_graph.clear_cache();
                    }
                    node_graph::Message::ConnectionAdded(connection) => {
                        self.node_graph.connections.push(connection);
                        self.node_graph.clear_cache();
                    }
                    node_graph::Message::Translated(translation) => {
                        self.node_graph.translation = translation;
                        self.node_graph.clear_cache();
                    }
                    node_graph::Message::Scaled(scaling, translation) => {
                        self.node_graph.scaling = scaling;
                        self.node_graph.translation = translation;
                        self.node_graph.clear_cache();
                    }
                }
            }
            Message::PaneResized(pane_grid::ResizeEvent { split, ratio }) => {
                self.panes.resize(split, ratio);
            }
            Message::PaneDragged(pane_grid::DragEvent::Dropped { pane, target }) => {
                self.panes.drop(pane, target);
            }
            Message::PaneDragged(_) => {}
        }
    }

    fn view(&self) -> Element<'_, Message> {
        let now = Instant::now();
        let dt = now.duration_since(self.last_view.get()).as_secs_f32() * 1000.0;
        self.last_view.set(now);
        if dt > 0.0 {
            self.frame_time_ms.set(dt);
        }

        let pane_grid = pane_grid::PaneGrid::new(&self.panes, |_pane_id, kind, _is_maximized| {
            let title = match kind {
                PaneKind::NodesMenu => "Nodes",
                PaneKind::NodeGraph => "Node Graph",
                PaneKind::Preview => "Preview",
                PaneKind::Blackboard => "Blackboard",
                PaneKind::MessageConsole => "Console",
            };

            let title_bar = pane_grid::TitleBar::new(text(title).size(12))
                .padding(6)
                .style(|_theme| {
                    iced::widget::container::Style {
                        background: Some(iced::Background::Color(
                            iced::Color::from_rgb(0.15, 0.15, 0.15),
                        )),
                        ..Default::default()
                    }
                });

            let body: Element<'_, Message> = match kind {
                PaneKind::NodesMenu => {
                    nodes_menu::view(&self.nodes_library, self.selected_tab)
                }
                PaneKind::NodeGraph => {
                    let graph_canvas: Element<'_, node_graph::Message> =
                        canvas(&self.node_graph)
                            .width(Length::Fill)
                            .height(Length::Fill)
                            .into();
                    graph_canvas.map(Message::NodeGraphMessage)
                }
                PaneKind::Preview => {
                    shader(preview::Preview)
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .into()
                }
                PaneKind::Blackboard => {
                    scrollable(blackboard::view())
                        .height(Length::Fill)
                        .into()
                }
                PaneKind::MessageConsole => {
                    scrollable(self.view_messages())
                        .height(Length::Fill)
                        .into()
                }
            };

            pane_grid::Content::new(body)
                .title_bar(title_bar)
                .style(|_theme| {
                    iced::widget::container::Style {
                        border: iced::Border {
                            color: iced::Color::from_rgb(0.3, 0.3, 0.3),
                            width: 1.0,
                            radius: 2.0.into(),
                        },
                        ..Default::default()
                    }
                })
        })
        .width(Length::Fill)
        .height(Length::Fill)
        .spacing(2)
        .on_resize(6, Message::PaneResized)
        .on_drag(Message::PaneDragged);

        let ms = self.frame_time_ms.get();
        let fps = if ms > 0.0 { 1000.0 / ms } else { 0.0 };
        let fps_text = text(format!("{:.1} fps  ({:.1} ms)", fps, ms))
            .size(11)
            .color(iced::Color::from_rgb(0.5, 0.9, 0.4));
        let fps_overlay = container(fps_text)
            .padding(4)
            .align_right(Length::Fill)
            .align_bottom(Length::Fill);

        stack![
            container(pane_grid).width(Length::Fill).height(Length::Fill),
            fps_overlay,
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }

    fn view_messages(&self) -> Element<'static, Message> {
        let messages: Vec<Element<Message>> = self
            .messages
            .iter()
            .rev()
            .map(|message| {
                let color = match message.level {
                    LogLevel::Error => iced::Color::from_rgb(1.0, 0.3, 0.3),
                    LogLevel::Warning => iced::Color::from_rgb(1.0, 0.8, 0.2),
                };
                text(message.short_message.clone())
                    .color(color)
                    .size(12)
                    .into()
            })
            .collect();

        column(messages).spacing(2).into()
    }

    fn subscription(&self) -> Subscription<Message> {
        let tick = iced::time::every(Duration::from_millis(16)).map(|_: iced::time::Instant| Message::Tick);
        let hot_reload = hot_reload::subscription();
        Subscription::batch([tick, hot_reload])
    }
}
