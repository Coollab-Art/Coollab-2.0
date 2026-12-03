//! Two Bricks of the test library importing its modules: Diamond imports `coollab::shapes`,
//! which imports `coollab::geometry`, and Ring of Copies imports `coollab::geometry` itself,
//! renaming its `TAU`. The Diamond is wired into the Ring of Copies, so both are spliced into one
//! shader, which holds `coollab::geometry` once: the module both reach is added once per shader.
//!
//! The picture: six white squares on transparent, evenly spaced on a circle around the middle of
//! the image, a quarter of its height from it (the Diamond's default centre, `(0.5, 0)`). Each is
//! the Diamond turned around the middle by a sixth of a turn more than the last, so its tilt turns
//! with it: the two on the horizontal axis stand on a corner, the four others lean 15 degrees one
//! way or the other.

use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use compiler::ir::UpdateRate;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{BrickText, GRAPH_UI_NODE_PIN, OutputDeclaration, PlacedScene, UiNodeKind};
use coollab_scenes::{EntryLocation, LibraryEntry, LibraryModules, MODULES_FOLDER};
use runtime::NodeId;
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::Package;
use slots::{LeafType, SlotId, SlotPath, SlotType};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const ROOT: SceneId = SceneId::from_raw(0);
const DIAMOND: SceneId = SceneId::from_raw(1);
const RING: SceneId = SceneId::from_raw(2);

pub fn test() -> Result<Project> {
    let diamond = ui_node("diamond", UiNodeKind::Scene(PlacedScene::new(DIAMOND)));
    let ring = ui_node("ring", UiNodeKind::Scene(PlacedScene::new(RING)));
    let image = ui_node("image", UiNodeKind::Output(image_output()?));
    let graph = UiGraph {
        scene: ROOT,
        nodes: vec![diamond, ring, image],
        connections: vec![
            wire(0, "main", 1, "shape")?,
            wire(1, "main", 2, GRAPH_UI_NODE_PIN)?,
        ],
    };
    Ok(Project {
        graph,
        shown: UiNodeIndex(2),
        scenes: scenes()?,
        authored: Authored::default(),
    })
}

/// The two Bricks of the test library, their imports resolved through its modules, as a
/// project's copies resolve them through the copies of the modules they import.
fn scenes() -> Result<Scenes> {
    let library = Path::new(env!("CARGO_MANIFEST_DIR")).join("library");
    let modules = SharedModuleResolver::new(library_modules(&library)?);
    let mut scenes = Scenes::new();
    for (id, name) in [(DIAMOND, "Diamond"), (RING, "Ring of Copies")] {
        let source = BrickText::read(&library.join(format!("Bricks/{name}.clbbrick")))?;
        let scene = Scene::from_source(
            id,
            name,
            SceneHashes::of_whole_source(utils::stable_hash(&source.text)),
            source.with_modules(modules.clone()),
        );
        scenes.insert_keeping_compiles(scene);
    }
    Ok(scenes)
}

/// Every module of the library at `root`, read as the package `coollab`: the test library stands
/// in for the shipped one.
fn library_modules(root: &Path) -> Result<LibraryModules> {
    let mut modules = LibraryModules::default();
    let mut folders = vec![root.join(MODULES_FOLDER)];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder)? {
            let path: PathBuf = entry?.path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let location = EntryLocation::from_path(&path, Package::Coollab, root)?;
            let text = std::fs::read_to_string(&path)?;
            modules.insert(&LibraryEntry::of_module(&location, &text)?);
        }
    }
    Ok(modules)
}

fn image_output() -> Result<OutputDeclaration> {
    Ok(OutputDeclaration {
        id: SlotId::new("image")?,
        label: "image".to_owned(),
        slot_type: SlotType::Leaf(LeafType::COLOR_IMAGE),
        archetype_part: None,
    })
}

fn ui_node(label: &str, kind: UiNodeKind) -> UiNode {
    UiNode {
        input_default: None,
        instance_label: label.to_owned(),
        id: NodeId::new(0, utils::stable_hash(label)),
        kind,
        update_rate: UpdateRate::EveryFrame,
        split_inputs: BTreeSet::new(),
        enabled: true,
        compile_time_values: Default::default(),
        filter: Default::default(),
    }
}

/// From the output `output` of the UiNode at `from` into the input `input`
/// of the one at `to`.
fn wire(from: usize, output: &str, to: usize, input: &str) -> Result<UiConnection> {
    Ok(UiConnection {
        from: UiNodeIndex(from),
        from_output: SlotPath::parse(output)?,
        to: UiNodeIndex(to),
        to_input: SlotPath::parse(input)?,
        conversion: None,
    })
}
