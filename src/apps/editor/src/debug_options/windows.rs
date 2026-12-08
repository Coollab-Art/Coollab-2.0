#[cfg(debug_assertions)]
use super::EGUI_DEBUG_ON_HOVER;
use super::bake_decisions::show_bake_decisions;
use super::hidden_entries::show_hidden_entries;
use super::profiler_frame_times::show_profiler_frame_times;
use super::profiler_op_profile::show_profiler_op_profile;
use super::profiler_scope_timings::show_profiler_scope_timings;
use super::runtime_resources::show_runtime_resources;
use super::tasks_monitor::show_tasks_monitor;
use super::value_changes::show_value_changes;
use super::{
    BAKES_DECISIONS, EGUI_INSPECTION, PROFILER_FRAME_TIMES, PROFILER_OP_PROFILE, PROFILER_SCOPE_TIMINGS,
    PROJECT_HIDDEN_ENTRIES, RUNTIME_RESOURCES, TASKS_MONITOR, VALUE_CHANGES, label,
};
use crate::command::CommandQueue;
use crate::command::commands::debug_options::{OptionValue, Set};
use crate::document::Document;
use crate::frame_times::EditorFrameTimes;
use crate::preview_profile::PreviewProfile;
use crate::resource_monitor::ResourceMonitor;
use crate::scope_recordings::ScopeRecordings;
use compiler::BakeDecisions;
use runtime::ValueStore;
use utils::{DebugOption, DebugOptionKind};

/// Applies the options egui reads, and draws the debug windows that are on.
#[expect(
    clippy::too_many_arguments,
    reason = "what each window shows, independent handles into the app"
)]
pub fn show_debug_views(
    ctx: &egui::Context,
    commands: &mut CommandQueue,
    tasks: &tasks::Tasks,
    scope_recordings: &mut ScopeRecordings,
    resource_monitor: &ResourceMonitor,
    preview_profile: &PreviewProfile,
    frame_times: &EditorFrameTimes,
    document: &Document,
    preview_values: Option<&ValueStore>,
    bake_decisions: &BakeDecisions,
) {
    #[cfg(debug_assertions)]
    if ctx.debug_on_hover() != EGUI_DEBUG_ON_HOVER.is_on() {
        ctx.set_debug_on_hover(EGUI_DEBUG_ON_HOVER.is_on());
    }
    show_window(&TASKS_MONITOR, ctx, commands, |ui, commands| {
        show_tasks_monitor(ui, tasks, commands);
    });
    if let Some(report) = scope_recordings.window_report(PROFILER_SCOPE_TIMINGS.is_on()) {
        show_window(&PROFILER_SCOPE_TIMINGS, ctx, commands, |ui, _| {
            show_profiler_scope_timings(ui, report);
        });
    }
    show_window(&RUNTIME_RESOURCES, ctx, commands, |ui, _| {
        show_runtime_resources(ui, resource_monitor);
    });
    show_window(&PROFILER_OP_PROFILE, ctx, commands, |ui, _| {
        egui::ScrollArea::both().show(ui, |ui| {
            show_profiler_op_profile(ui, preview_profile, document)
        });
    });
    show_window(&PROFILER_FRAME_TIMES, ctx, commands, |ui, _| {
        show_profiler_frame_times(ui, frame_times);
    });
    show_window(&VALUE_CHANGES, ctx, commands, |ui, _| {
        show_value_changes(ui, preview_values, document);
    });
    show_window(&PROJECT_HIDDEN_ENTRIES, ctx, commands, |ui, _| {
        egui::ScrollArea::both().show(ui, |ui| show_hidden_entries(ui, document));
    });
    show_window(&BAKES_DECISIONS, ctx, commands, |ui, _| {
        egui::ScrollArea::both().show(ui, |ui| {
            show_bake_decisions(ui, bake_decisions, document)
        });
    });
    show_window(&EGUI_INSPECTION, ctx, commands, |ui, _| {
        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::CollapsingHeader::new("Settings").show(ui, |ui| ctx.settings_ui(ui));
            egui::CollapsingHeader::new("Inspection").show(ui, |ui| ctx.inspection_ui(ui));
            egui::CollapsingHeader::new("Memory").show(ui, |ui| ctx.memory_ui(ui));
            egui::CollapsingHeader::new("Textures").show(ui, |ui| ctx.texture_ui(ui));
        });
    });
}

/// The window of a `Window` option, while it is on. Closing it switches the
/// option off, through a command like every other change.
fn show_window(
    option: &'static DebugOption,
    ctx: &egui::Context,
    commands: &mut CommandQueue,
    add_contents: impl FnOnce(&mut egui::Ui, &mut CommandQueue),
) {
    debug_assert_eq!(option.kind, DebugOptionKind::Window);
    if !option.is_on() {
        return;
    }
    let mut open = true;
    egui::Window::new(label(option))
        .open(&mut open)
        .show(ctx, |ui| add_contents(ui, commands));
    if !open {
        commands.push(Set {
            id: option.id.to_owned(),
            value: OptionValue::On(false),
        });
    }
}
