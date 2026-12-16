//! Every command, by id: what an external caller names it, the schema of its
//! arguments, and how to build one from JSON. The one list adding a command
//! must be added to - the palette, `commands_registry.list` and `POST /command` all
//! read it, so nothing can be reachable from one and not the others. Why a
//! list rather than link-time registration: `177-Command and Edit.md`.

use super::{Command, CommandId, Risk, StaticRisk, commands};
use serde::Deserialize;
use serde_json::{Map, Value};
use utils::{Result, ResultExt, user_error};

pub struct CommandInfo {
    /// Dotted, `group.verb` - `graph.add_node`, grouped by what the command
    /// acts on. What a client sends, and what an MCP tool is called.
    pub id: &'static str,
    /// The JSON Schema of the arguments, from the command's own derive. Its
    /// `description` is the struct's doc comment, so the help text is written
    /// once and cannot drift from the code.
    pub schema: fn() -> schemars::Schema,
    pub risk: Risk,
    /// Sends something out of the machine - `feedback.send` - registered
    /// with `outward_entry!`. A fact apart from `risk`, which is about what
    /// the user can lose (`190-Command Risk.md`); MCP's `openWorldHint`.
    pub open_world: bool,
    /// Also a button in the Debug menu, registered with `debug_entry!`.
    pub is_debug_button: bool,
    parse: fn(Value) -> Result<Box<dyn Command>>,
}

/// The id is spelled from the file: `graph::add_node::AddNode` is
/// `graph.add_node`, so the two cannot disagree
/// (`184-Command Ids and Groups.md`). The file path is only named to check it
/// holds the command; everything else goes through the group's re-export,
/// the path call sites use.
macro_rules! entry {
    ($group:ident :: $file:ident :: $command:ident) => {
        entry!(@flags false, false, $group::$file::$command)
    };
    (@flags $is_debug_button:literal, $open_world:literal, $group:ident :: $file:ident :: $command:ident) => {
        CommandInfo {
            id: <commands::$group::$command as CommandId>::ID,
            schema: || schemars::schema_for!(commands::$group::$command),
            risk: <commands::$group::$file::$command as StaticRisk>::RISK,
            open_world: $open_world,
            is_debug_button: $is_debug_button,
            parse: |args| {
                Ok(Box::new(serde_json::from_value::<
                    commands::$group::$command,
                >(args)?))
            },
        }
    };
}

/// An `entry!` that is also a button in the Debug menu. It must take no
/// arguments, since a button has none to give. A button is a command rather
/// than a kind of debug option: `185-Debug Options.md`.
macro_rules! debug_entry {
    ($group:ident :: $file:ident :: $command:ident) => {
        entry!(@flags true, false, $group::$file::$command)
    };
}

/// An `entry!` whose command sends something out of the machine.
macro_rules! outward_entry {
    ($group:ident :: $file:ident :: $command:ident) => {
        entry!(@flags false, true, $group::$file::$command)
    };
}

/// The registry, and a [`CommandId`] for every command in it - spelled the
/// same way, so code naming the type gets the same id a client sends.
macro_rules! registry {
    ($($entry:ident!($group:ident :: $file:ident :: $command:ident)),* $(,)?) => {
        $(
            impl CommandId for commands::$group::$command {
                const ID: &'static str = concat!(stringify!($group), ".", stringify!($file));
            }
        )*

        pub const REGISTRY: &[CommandInfo] = &[$($entry!($group::$file::$command)),*];
    };
}

registry! {
    entry!(asset::copy_in::CopyIn),
    entry!(asset::relink::Relink),
    entry!(asset::relinked::Relinked),
    entry!(asset::locate_dialog::LocateDialog),
    entry!(audio::pick_file::PickFile),
    entry!(audio::set_source::SetSource),
    entry!(audio_levels::add_band::AddBand),
    entry!(audio_levels::remove_band::RemoveBand),
    entry!(audio_levels::rename_band::RenameBand),
    entry!(audio_levels::move_band::MoveBand),
    entry!(audio_levels::set_band_span::SetBandSpan),
    entry!(graph::add_node::AddNode),
    entry!(graph::move_node_into_wire::MoveNodeIntoWire),
    entry!(graph::move_nodes::MoveNodes),
    entry!(graph::move_nodes_by::MoveNodesBy),
    entry!(graph::set_slot_value::SetSlotValue),
    entry!(graph::set_editing_spec::SetEditingSpec),
    entry!(graph::set_enabled::SetEnabled),
    entry!(graph::set_expression::SetExpression),
    entry!(graph::set_filter::SetFilter),
    entry!(graph::set_bake::SetBake),
    entry!(graph::set_resolution_scale::SetResolutionScale),
    entry!(graph::halve_resolution_scale::HalveResolutionScale),
    entry!(graph::set_label::SetLabel),
    entry!(graph::set_placed_as::SetPlacedAs),
    entry!(graph::convert_to_input::ConvertToInput),
    entry!(graph::convert_to_local_value::ConvertToLocalValue),
    entry!(graph::pick_scene::PickScene),
    entry!(graph::pick_implementation::PickImplementation),
    entry!(graph::expand_into_node::ExpandIntoNode),
    entry!(graph::expand_bridge::ExpandBridge),
    entry!(graph::collapse_into_input::CollapseIntoInput),
    entry!(graph::split_pin::SplitPin),
    entry!(graph::recompose_pin::RecomposePin),
    entry!(graph::update_all_nodes::UpdateAllNodes),
    entry!(graph::update_only_node::UpdateOnlyNode),
    entry!(graph::connect::Connect),
    entry!(graph::connect_to_output::ConnectToOutput),
    entry!(graph::set_wire_conversion::SetWireConversion),
    entry!(graph::reset_wire_conversion::ResetWireConversion),
    entry!(graph::delete::Delete),
    entry!(graph::portable_nodes::PortableNodes),
    entry!(graph::copy::Copy),
    entry!(graph::cut::Cut),
    entry!(graph::paste::Paste),
    entry!(graph::duplicate::Duplicate),
    entry!(scene::add::Add),
    entry!(scene::rename::Rename),
    entry!(scene::reveal_file::RevealFile),
    entry!(scene::set_metadata::SetMetadata),
    entry!(scene::set_particle_shape::SetParticleShape),
    entry!(scene::set_resolution_scale::SetResolutionScale),
    entry!(scene::delete::Delete),
    entry!(scene::show::Show),
    entry!(scene::add_exported::AddExported),
    entry!(scene::export::Export),
    entry!(scene::export_dialog::ExportDialog),
    entry!(scene::import::Import),
    entry!(scene::import_dialog::ImportDialog),
    entry!(scene::update_from_origin::UpdateFromOrigin),
    entry!(scene::update_all_from_origin::UpdateAllFromOrigin),
    entry!(controllers::drive_value::DriveValue),
    entry!(controllers::learn::Learn),
    entry!(controllers::map::Map),
    entry!(controllers::remove::Remove),
    entry!(controllers::set_action::SetAction),
    entry!(controllers::set_learn_mode::SetLearnMode),
    entry!(controllers::set_range::SetRange),
    entry!(controllers::set_reading::SetReading),
    entry!(controllers::set_takeover::SetTakeover),
    entry!(controllers::stop_learning::StopLearning),
    entry!(audio_window::close::Close),
    entry!(audio_window::open::Open),
    entry!(controllers_window::close::Close),
    entry!(controllers_window::open::Open),
    entry!(table::new::New),
    entry!(table::make_editable::MakeEditable),
    entry!(table::made_editable::MadeEditable),
    entry!(table::set_cell::SetCell),
    entry!(table::add_row::AddRow),
    entry!(table::remove_row::RemoveRow),
    entry!(table::add_column::AddColumn),
    entry!(table::remove_column::RemoveColumn),
    entry!(table::set_column::SetColumn),
    entry!(table::export_csv::ExportCsv),
    entry!(table::export_csv_and_overwrite::ExportCsvAndOverwrite),
    entry!(table::export_csv_dialog::ExportCsvDialog),
    entry!(canvas::select::Select),
    entry!(canvas::show_performance::ShowPerformance),
    entry!(canvas::focus::Focus),
    entry!(history::undo::Undo),
    entry!(history::undo_if_last::UndoIfLast),
    entry!(history::redo::Redo),
    entry!(history::end_entry::EndEntry),
    entry!(history::batch::Batch),
    entry!(nodes_menu::open::Open),
    entry!(nodes_menu::open_for_cell::OpenForCell),
    entry!(palette::open::Open),
    entry!(palette::close::Close),
    entry!(preview::screenshot::Screenshot),
    debug_entry!(preview::recompile::Recompile),
    entry!(preview::pause::Pause),
    entry!(preview::play::Play),
    entry!(preview::reset_time::ResetTime),
    entry!(preview::resume_after_gpu_crash::ResumeAfterGpuCrash),
    entry!(preview::seek::Seek),
    entry!(preview::set_speed::SetSpeed),
    entry!(preview::show_output::ShowOutput),
    entry!(preview::trigger_event::TriggerEvent),
    entry!(render::image::Image),
    entry!(render::export_image::ExportImage),
    entry!(render::export_image_and_overwrite::ExportImageAndOverwrite),
    entry!(window::screenshot::Screenshot),
    entry!(window::ui_tree::UiTree),
    entry!(window::click::Click),
    entry!(document::dump::Dump),
    entry!(errors::list::List),
    entry!(commands_registry::list::List),
    entry!(process::quit::Quit),
    entry!(process::quit_anyway::QuitAnyway),
    entry!(process::quit_when_done::QuitWhenDone),
    entry!(process::status::Status),
    entry!(conflicts::list::List),
    entry!(conflicts::keep::Keep),
    entry!(conflicts::use_other::UseOther),
    entry!(conflicts::settle_cell::SettleCell),
    entry!(conflicts::settle_orphan::SettleOrphan),
    entry!(switcher::fill_cell::FillCell),
    entry!(switcher::move_clip::MoveClip),
    entry!(switcher::remove_clip::RemoveClip),
    entry!(switcher::add_layer::AddLayer),
    entry!(switcher::remove_layer::RemoveLayer),
    entry!(switcher::move_layer::MoveLayer),
    entry!(switcher::rename_layer::RenameLayer),
    entry!(switcher::add_column::AddColumn),
    entry!(switcher::remove_column::RemoveColumn),
    entry!(switcher::move_column::MoveColumn),
    entry!(switcher::rename_column::RenameColumn),
    entry!(switcher::set_while_hidden::SetWhileHidden),
    entry!(project::new::New),
    entry!(project::open::Open),
    entry!(project::open_dialog::OpenDialog),
    entry!(project::save_as::SaveAs),
    entry!(project::save_as_dialog::SaveAsDialog),
    entry!(project::import::Import),
    entry!(project::import_dialog::ImportDialog),
    entry!(project::import_folder_dialog::ImportFolderDialog),
    entry!(project::add_imported::AddImported),
    entry!(project::clean_up::CleanUp),
    entry!(project::cleanup_dialog::CleanupDialog),
    entry!(debug_options::list::List),
    entry!(debug_options::set::Set),
    entry!(debug_options::reset_all::ResetAll),
    entry!(user_settings::list::List),
    entry!(user_settings::set::Set),
    entry!(user_settings::set_theme::SetTheme),
    entry!(virtual_controller::close::Close),
    entry!(virtual_controller::move_slider::MoveSlider),
    entry!(virtual_controller::open::Open),
    entry!(virtual_controller::press_button::PressButton),
    entry!(machine_settings::list::List),
    entry!(machine_settings::set::Set),
    entry!(image_export_dialog::open::Open),
    entry!(image_export_dialog::close::Close),
    entry!(image_export_dialog::set::Set),
    entry!(image_export_dialog::export::Export),
    entry!(image_export_dialog::export_and_overwrite::ExportAndOverwrite),
    entry!(log::read::Read),
    entry!(log::reveal::Reveal),
    entry!(profiler::start_recording::StartRecording),
    entry!(profiler::stop_recording::StopRecording),
    entry!(profiler::stop_recording_and_write_trace::StopRecordingAndWriteTrace),
    entry!(profiler::read_scope_timings::ReadScopeTimings),
    entry!(profiler::read_preview_costs::ReadPreviewCosts),
    entry!(profiler::read_frame_times::ReadFrameTimes),
    entry!(profiler::start_performance_report::StartPerformanceReport),
    entry!(profiler::stop_performance_report::StopPerformanceReport),
    entry!(gpu::capture_frames::CaptureFrames),
    entry!(runtime::read_counters::ReadCounters),
    entry!(runtime::read_resources::ReadResources),
    entry!(help::about::About),
    entry!(feedback::open::Open),
    entry!(feedback::open_performance_report::OpenPerformanceReport),
    entry!(feedback::preview::Preview),
    outward_entry!(feedback::send::Send),
    entry!(feedback::dismiss_crash::DismissCrash),
    entry!(tasks::list::List),
    entry!(tasks::get::Get),
    entry!(tasks::read_statistics::ReadStatistics),
    entry!(tasks::cancel::Cancel),
    entry!(tasks::pause::Pause),
    entry!(tasks::resume::Resume),
    entry!(tasks::set_family::SetFamily),
    debug_entry!(tasks::start_dummy::StartDummy),
    debug_entry!(errors::raise_internal::RaiseInternal),
    debug_entry!(process::crash::Crash),
}

/// One command as a client writes it: its id and, unless it takes none, its
/// arguments.
#[derive(Deserialize)]
pub struct CommandCall {
    pub id: String,
    #[serde(default)]
    pub args: Option<Value>,
}

/// Builds the command a client asked for. An unknown id lists what it could
/// have been.
pub fn parse(call: CommandCall) -> Result<Box<dyn Command>> {
    let Some(info) = REGISTRY.iter().find(|info| info.id == call.id) else {
        let candidates = utils::list_by_similarity(&call.id, REGISTRY.iter().map(|info| info.id));
        return Err(user_error!(
            "no command named `{}` - did you mean one of: {candidates}",
            call.id
        ));
    };
    // Sending nothing and sending `{}` mean the same thing. A command with no
    // arguments deserializes from `null` and one whose arguments are all
    // optional from `{}`, so no arguments tries both - the `{}` error last,
    // since "missing field" is the one that tells a caller what to send.
    let args = match call.args {
        None => Value::Null,
        Some(Value::Object(fields)) if fields.is_empty() => Value::Null,
        Some(args) => args,
    };
    let parsed = if args.is_null() {
        (info.parse)(Value::Null).or_else(|_| (info.parse)(Value::Object(Map::new())))
    } else {
        (info.parse)(args)
    };
    parsed.with_context(|| format!("`{}` did not accept these arguments", call.id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(id: &str, args: Value) -> CommandCall {
        CommandCall {
            id: id.to_owned(),
            args: Some(args),
        }
    }

    #[test]
    fn an_unknown_id_is_an_error() {
        assert!(parse(call("graph.add_nod", json!({}))).is_err());
    }

    #[test]
    fn missing_or_mistyped_arguments_are_an_error() {
        assert!(parse(call("graph.move_nodes_by", json!({}))).is_err());
        assert!(
            parse(call(
                "graph.move_nodes_by",
                json!({ "nodes": [], "delta": "sideways" })
            ))
            .is_err()
        );
    }

    /// The leniency the docs promise: `{}` and nothing at all both mean "no
    /// arguments".
    #[test]
    fn a_command_without_arguments_takes_none_or_an_empty_object() {
        assert!(parse(call("history.undo", json!({}))).is_ok());
        assert!(
            parse(CommandCall {
                id: "history.undo".to_owned(),
                args: None,
            })
            .is_ok()
        );
    }

    /// Same leniency for a command that takes arguments, all of them optional.
    #[test]
    fn a_command_with_only_optional_arguments_takes_none() {
        assert!(
            parse(CommandCall {
                id: "tasks.start_dummy".to_owned(),
                args: None,
            })
            .is_ok()
        );
        assert!(parse(call("tasks.start_dummy", json!({}))).is_ok());
        assert!(parse(call("tasks.start_dummy", json!({ "seconds": 2.0 }))).is_ok());
    }

    /// Every registered command has a schema that says what it is, so
    /// `commands_registry.list` never hands an agent a nameless tool.
    #[test]
    fn every_command_documents_itself() {
        for info in REGISTRY {
            let schema = (info.schema)();
            let description = schema.as_value().get("description");
            assert!(
                description.is_some_and(|text| !text.as_str().unwrap_or("").is_empty()),
                "`{}` has no doc comment to describe it with",
                info.id
            );
        }
    }

    /// A button has no arguments to give.
    #[test]
    fn every_debug_button_takes_no_arguments() {
        for info in REGISTRY.iter().filter(|info| info.is_debug_button) {
            assert!(
                parse(CommandCall {
                    id: info.id.to_owned(),
                    args: None,
                })
                .is_ok(),
                "`{}` is a debug button but needs arguments",
                info.id
            );
        }
    }

    #[test]
    fn ids_are_unique() {
        let mut ids: Vec<&str> = REGISTRY.iter().map(|info| info.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), REGISTRY.len());
    }
}
