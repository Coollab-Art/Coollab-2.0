// See `66-Project Save-Load.md`

use std::collections::HashMap;
use std::path::PathBuf;

use runtime::midi::{MidiAction, MidiEventId};
use runtime_desc::output_configuration::OutputConfig;
use serde::{Deserialize, Serialize};
use variables::prelude::Blackboard;

const FILE_NAME: &str = "coollab_project.json5";
const VERSION: u32 = 1;

/// A single MIDI mapping entry (JSON-friendly representation of `HashMap<MidiEventId, MidiAction>`).
#[derive(Serialize, Deserialize)]
struct MidiMappingEntry {
    event: MidiEventId,
    action: MidiAction,
}

#[derive(Serialize, Deserialize)]
pub struct ProjectData {
    pub version: u32,
    /// Each scene is a list of layer paths (first = base generator, rest = post-process).
    /// Single-element arrays are equivalent to the old `Vec<String>` format.
    pub scene_paths: Vec<Vec<String>>,
    /// Switcher-level post-process layers applied on top of the entire switcher output.
    #[serde(default)]
    pub post_layer_paths: Vec<String>,
    pub blackboard: Blackboard,
    pub output_configs: Vec<OutputConfig>,
    #[serde(default)]
    midi_mappings: Vec<MidiMappingEntry>,
}

impl ProjectData {
    pub fn midi_mappings_as_hashmap(&self) -> HashMap<MidiEventId, MidiAction> {
        self.midi_mappings
            .iter()
            .map(|entry| (entry.event.clone(), entry.action.clone()))
            .collect()
    }
}

/// Saves the project state to disk.
fn save(
    scene_paths: Vec<Vec<String>>,
    post_layer_paths: Vec<String>,
    blackboard: Blackboard,
    output_configs: Vec<OutputConfig>,
    midi_mappings: HashMap<MidiEventId, MidiAction>,
) -> utils::Result<()> {
    let data = ProjectData {
        version: VERSION,
        scene_paths,
        post_layer_paths,
        blackboard,
        output_configs,
        midi_mappings: midi_mappings
            .into_iter()
            .map(|(event, action)| MidiMappingEntry { event, action })
            .collect(),
    };
    let json = json5::to_string(&data)?;
    std::fs::write(file_path(), json)?;
    Ok(())
}

/// Saves the project by reading from the global statics.
/// Clones all data under short-lived locks, then writes to disk without holding any lock.
pub fn save_from_globals() -> utils::Result<()> {
    let saved = crate::SCENE_PATHS
        .get()
        .ok_or("SCENE_PATHS not initialized")?
        .lock()
        .map_err(|error| format!("Failed to lock SCENE_PATHS: {error}"))?
        .clone();
    let scene_paths = saved.scenes;
    let post_layer_paths = saved.post_layers;
    let blackboard = crate::BLACKBOARD
        .get()
        .ok_or("BLACKBOARD not initialized")?
        .lock()
        .map_err(|error| format!("Failed to lock BLACKBOARD: {error}"))?
        .clone();
    let output_configs = crate::OUTPUT_CONFIGS
        .get()
        .ok_or("OUTPUT_CONFIGS not initialized")?
        .lock()
        .map_err(|error| format!("Failed to lock OUTPUT_CONFIGS: {error}"))?
        .clone();
    let midi_manager = crate::MIDI_MANAGER
        .get()
        .ok_or("MIDI_MANAGER not initialized")?
        .lock()
        .map_err(|error| format!("Failed to lock MIDI_MANAGER: {error}"))?;
    let midi_mappings = midi_manager.mappings().clone();
    drop(midi_manager);
    save(
        scene_paths,
        post_layer_paths,
        blackboard,
        output_configs,
        midi_mappings,
    )
}

/// Loads the project from disk. Returns `Ok(None)` if the file does not exist.
pub fn load() -> utils::Result<Option<ProjectData>> {
    let path = file_path();
    if !path.exists() {
        return Ok(None);
    }
    let content = std::fs::read_to_string(&path)?;
    let data: ProjectData = json5::from_str(&content)?;
    if data.version != VERSION {
        return Err(format!(
            "Unsupported project version {} (expected {VERSION})",
            data.version
        )
        .into());
    }
    Ok(Some(data))
}

pub fn file_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|parent| parent.join(FILE_NAME)))
        .unwrap_or_else(|| PathBuf::from(FILE_NAME))
}
