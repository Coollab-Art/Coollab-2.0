//! Which tabs the editor has, how they are laid out, and what each one draws.

use utils::ImageSize;

use crate::command::CommandQueue;
use crate::command::commands::table::shown_table;
use crate::controller_widgets::MappingContext;
use crate::controllers::Controllers;
use crate::document::Document;
use crate::editor_state::WidgetRenders;
use crate::errors::Errors;
use crate::inspector::show_inspector;
use crate::mappable_value::ValueSources;
use crate::node_graph::{NodeGraphState, PerformanceBadges};
use crate::preview::{
    BoundTexture, Busy, PLAYBACK_BAR_HEIGHT, show_playback_bar, show_preview, show_preview_overlay,
};
use crate::project::{Origins, PreviewView};
use crate::project_tab::show_project_tab;
use crate::table_tab::show_table_tab;
use compiler::BakeDecisions;
use coollab_scenes::SceneLibrary;

pub enum Tab {
    Preview,
    NodeGraph,
    Inspector,
    Project,
    Table,
}

pub struct TabViewerImpl<'a> {
    pub node_graph: &'a mut NodeGraphState,
    pub document: &'a Document,
    /// What the Inspector's function input dropdowns list, with the
    /// project's scenes.
    pub library: &'a SceneLibrary,
    /// Where every tab puts what the user asked for. Read-only document,
    /// write-only commands: no tab changes anything directly.
    pub commands: &'a mut CommandQueue,
    pub preview_texture: Option<&'a BoundTexture>,
    pub preview_size: &'a mut Option<ImageSize>,
    /// The renders the Inspector's widgets draw over.
    pub widget_renders: &'a mut WidgetRenders,
    /// Whether each function the preview reads is read baked, and why: beside a UiNode's bake
    /// switch in the Inspector.
    pub bake_decisions: &'a BakeDecisions,
    pub errors: &'a mut Errors,
    /// What the files the project's scenes came from hold now.
    pub origins: &'a Origins,
    pub frames_per_second: f32,
    /// Why the preview shows a spinner, once it has been busy long enough.
    pub busy: Option<Busy>,
    /// Each UiNode's time, while `graph.show_performance` is on.
    pub performance_badges: Option<PerformanceBadges<'a>>,
    /// What the bar under the preview shows.
    pub playback: PreviewView,
    /// The controls mapped onto the values the Inspector shows, and Learn
    /// mode.
    pub controllers: &'a Controllers,
}

impl<'a> egui_dock::TabViewer for TabViewerImpl<'a> {
    type Tab = Tab;

    fn title(&mut self, tab: &mut Tab) -> egui::WidgetText {
        match tab {
            Tab::Preview => "Preview".into(),
            Tab::NodeGraph => "Nodes".into(),
            Tab::Inspector => "Inspector".into(),
            Tab::Project => "Project".into(),
            Tab::Table => "Table".into(),
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Tab) {
        match tab {
            Tab::Preview => {
                // The bar below the image, not over it: the image takes the rest.
                let tab = ui.max_rect();
                let (image, bar) =
                    tab.split_top_bottom_at_y((tab.bottom() - PLAYBACK_BAR_HEIGHT).max(tab.top()));
                let mut image_ui = ui.new_child(egui::UiBuilder::new().max_rect(image));
                show_preview(
                    &mut image_ui,
                    self.preview_texture,
                    self.preview_size,
                    self.errors,
                    self.commands,
                    self.frames_per_second,
                    self.busy,
                );
                show_preview_overlay(&mut image_ui, self.document, self.node_graph, self.commands);
                let layout = egui::Layout::left_to_right(egui::Align::Center);
                let mut bar_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(bar.shrink2(egui::vec2(6.0, 2.0)))
                        .layout(layout),
                );
                let context = MappingContext {
                    sources: ValueSources {
                        document: self.document,
                        preview: self.playback,
                    },
                    controllers: self.controllers,
                };
                show_playback_bar(&mut bar_ui, context, self.commands);
                ui.advance_cursor_after_rect(tab);
            }
            Tab::NodeGraph => {
                self.node_graph.show(
                    ui,
                    self.document,
                    self.origins,
                    self.commands,
                    self.errors,
                    self.performance_badges,
                );
            }
            Tab::Inspector => show_inspector(
                ui,
                self.document,
                self.controllers,
                self.playback,
                self.node_graph,
                self.library,
                self.widget_renders,
                self.bake_decisions,
                self.commands,
            ),
            Tab::Project => show_project_tab(ui, self.document, self.origins, self.commands),
            Tab::Table => show_table_tab(
                ui,
                self.document,
                shown_table(self.document, self.node_graph),
                self.commands,
            ),
        }
    }

    /// Must not depend on where the tab currently sits: egui_dock keys the tab's
    /// `Ui` off this, so a positional id flips between egui's two render passes
    /// and takes every widget id nested inside the tab with it.
    /// See `172-Editor UI Libraries.md`.
    fn id(&mut self, tab: &mut Tab) -> egui::Id {
        egui::Id::unique(match tab {
            Tab::Preview => "preview",
            Tab::NodeGraph => "node_graph",
            Tab::Inspector => "inspector",
            Tab::Project => "project",
            Tab::Table => "table",
        })
    }

    fn is_closeable(&self, _tab: &Tab) -> bool {
        false
    }
}

/// Layout: the graph across most of the width, and beside it the Inspector -
/// the Project and Table tabs behind it - over the Preview.
pub fn create_dock_state() -> egui_dock::DockState<Tab> {
    let mut dock_state = egui_dock::DockState::new(vec![Tab::NodeGraph]);
    let surface = dock_state.main_surface_mut();

    let [_graph, right] = surface.split_right(
        egui_dock::NodeIndex::root(),
        0.65,
        vec![Tab::Inspector, Tab::Project, Tab::Table],
    );
    surface.split_below(right, 0.58, vec![Tab::Preview]);

    dock_state
}
