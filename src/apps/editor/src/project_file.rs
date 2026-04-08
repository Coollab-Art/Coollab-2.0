// See `Project Save-Load.md`

use std::path::PathBuf;

use runtime_desc::output_configuration::OutputConfig;
use serde::{Deserialize, Serialize};
use variables::prelude::Blackboard;

const FILE_NAME: &str = "coollab_project.json5";
const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
pub struct ProjectData {
    pub version: u32,
    pub scene_paths: Vec<String>,
    pub blackboard: Blackboard,
    pub output_configs: Vec<OutputConfig>,
}

/// Saves the project state to disk.
pub fn save(
    scene_paths: &[String],
    blackboard: &Blackboard,
    output_configs: &[OutputConfig],
) -> utils::Result<()> {
    let data = ProjectData {
        version: VERSION,
        scene_paths: scene_paths.to_vec(),
        blackboard: blackboard.clone(),
        output_configs: output_configs.to_vec(),
    };
    let json = json5::to_string(&data)?;
    std::fs::write(file_path(), json)?;
    Ok(())
}

/// Saves the project by reading from the global statics.
/// Clones all data under short-lived locks, then writes to disk without holding any lock.
pub fn save_from_globals() -> utils::Result<()> {
    let scene_paths = crate::SCENE_PATHS
        .get()
        .ok_or("SCENE_PATHS not initialized")?
        .lock()
        .map_err(|error| format!("Failed to lock SCENE_PATHS: {error}"))?
        .clone();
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
    save(&scene_paths, &blackboard, &output_configs)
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
