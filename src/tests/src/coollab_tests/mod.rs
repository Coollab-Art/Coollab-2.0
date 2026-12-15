//! Coollab's own scene formats, each test building a [`Project`] as the
//! editor holds it (`268-Coollab-Format Snapshot Tests.md`).

mod _extras_bake_cost;
mod audio;
mod bricks;
mod built_in;
mod graph;
mod particles;
mod plots;
mod switcher;
mod table;
mod video;

use crate::Result;
use crate::graph_tests::verify_all_files_registered;
use crate::test_definition::{Authored, IntoRoot, Root, TestDef};
use compiler::SharedModuleResolver;
use coollab_formats::ui_graph::NodeId;
use coollab_formats::ui_graph::{
    Producer, UiConnection, UiGraph, UiNode, UiNodeIndex, build_preview_graph, owned_id,
    place_owned_defaults,
};
use coollab_formats::{
    BrickText, BuiltInSource, CompileTimeValues, GRAPH_UI_NODE_PIN, InputDeclaration,
    NestedUiPlacement, OutputDeclaration, Placement, StoredKind, ValueDeclaration, shipped_modules,
};
use coollab_scenes::SceneCopySource;
use runtime::{AuthoredTables, TableId};
use scene_format::{
    FileFormat, Placed, PlacedAs, Scene, SceneHashes, SceneId, ScenePlacementId, Scenes,
};
use slots::{BridgeStep, EditingSpec, LeafType, LibraryEntryId, SlotId, SlotType, ValueType};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use utils::{ResultExt, internal_error};

pub fn tests() -> Result<Vec<TestDef>> {
    let mut all = Vec::new();
    all.extend(_extras_bake_cost::tests());
    all.extend(audio::tests());
    all.extend(bricks::tests());
    all.extend(built_in::tests());
    all.extend(graph::tests());
    all.extend(particles::tests());
    all.extend(plots::tests());
    all.extend(switcher::tests());
    all.extend(table::tests());
    all.extend(video::tests());
    verify_all_files_registered(&all, "coollab_tests")?;
    Ok(all)
}

/// Declares the Coollab-format tests of a group, as `graph_tests!` does a
/// group of graph tests: each builder returns a [`Project`].
#[macro_export]
macro_rules! coollab_tests {
    ($($tokens:tt)*) => {
        $crate::graph_tests!($($tokens)*);
    };
}

/// A project as the editor holds it, and what its preview shows.
pub struct Project {
    /// The graph scene shown.
    pub graph: UiGraph,
    /// Its UiNode the preview shows: an Output, as the editor does, or any
    /// other UiNode - the only way to see a Table, which no Output holds yet.
    pub shown: UiNodeIndex,
    /// The project's scenes, which the UiNodes run.
    pub scenes: Scenes,
    /// What the editor writes into the simulation from the document.
    pub authored: Authored,
}

/// The graph built as the preview builds it, each input left unwired fed the UiNodes its
/// defaults place, as the editor's document holds them. A warning of the build fails the
/// test: a test shows what a scene gives, not what it degraded to.
impl IntoRoot for Project {
    fn into_root(mut self) -> Result<Root> {
        as_the_document_holds(&mut self.graph, &self.scenes, &mut self.authored.tables)?;
        let (graph, warnings) = build_preview_graph(&self.graph, self.shown, &self.scenes)
            .context("building the shown graph as the preview does")?;
        if let Some(warning) = warnings.into_iter().next() {
            return Err(warning.context("building the shown graph warned"));
        }
        Ok(Root {
            node: Box::new(graph),
            authored: self.authored,
        })
    }
}

/// What the editor's document holds of `graph` that a graph built without one lacks, against
/// `scenes`: its UiNodes' defaults placed into their inputs, as UiNodes they own, and the table
/// each holds as placed, into `tables` - where the test sets none.
pub(super) fn as_the_document_holds(
    graph: &mut UiGraph,
    scenes: &Scenes,
    tables: &mut AuthoredTables,
) -> Result<()> {
    let set: Vec<TableId> = tables.ids().collect();
    for (node, slot, table) in place_owned_defaults(graph, scenes, None)? {
        let id = TableId::of_unwired_input(graph.scene, node.as_authored(), &slot);
        if !set.contains(&id) {
            tables.set(id, table.cells()?);
        }
    }
    Ok(())
}

// The copies of the shipped Soft Shape and Particle Shape a Sprites draws by default.
const DEFAULT_SOFT_SHAPE: SceneId = SceneId::from_raw(52);
const DEFAULT_PARTICLE_SHAPE: SceneId = SceneId::from_raw(53);

/// Adds to `scenes` the built-in Sprites as the scene `id`, and the copies of what it draws by
/// default, a Soft Shape of a Particle Shape, as a project copies them along with it.
fn add_sprites(scenes: &mut Scenes, id: SceneId) -> Result<()> {
    scenes.insert_keeping_compiles(shipped_brick(DEFAULT_SOFT_SHAPE, "Soft Shape")?);
    scenes.insert_keeping_compiles(shipped_brick(DEFAULT_PARTICLE_SHAPE, "Particle Shape")?);
    let source = SceneCopySource::BuiltIn(BuiltInSource {
        id: "particles.sprites".to_owned(),
    });
    let hashes = SceneHashes::of_whole_source(source.version_hash());
    let sprites = Scene::from_source(
        id,
        "Sprites",
        hashes,
        source.with_modules(shipped_modules()),
    );
    scenes.insert_keeping_compiles(sprites.with_owned_entry_copies(BTreeMap::from([
        ("coollab::Soft Shape".parse()?, DEFAULT_SOFT_SHAPE),
        ("coollab::Particle Shape".parse()?, DEFAULT_PARTICLE_SHAPE),
    ])));
    Ok(())
}

/// The copies of the shipped Function to Curve and Curve to Shape a wire goes through.
const BRIDGE_STEPS: [(BridgeStep, SceneId); 2] = [
    (BridgeStep::FunctionToCurve, SceneId::from_raw(54)),
    (BridgeStep::CurveToShape, SceneId::from_raw(55)),
];

/// `project`, its graph resolving the scenes a wire goes through ([`slots::Bridge`]) to copies of
/// the shipped Bricks, as a project copies them for its bridged wires.
fn with_bridge_copies(mut project: Project) -> Result<Project> {
    for (step, id) in BRIDGE_STEPS {
        add_shipped_brick(&mut project.scenes, id, step.name())?;
        project.graph.owned_entry_copies.insert(step.entry(), id);
    }
    Ok(project)
}

/// A UiNode labelled `label`, its id derived from the label.
fn ui_node(label: &str, kind: StoredKind) -> UiNode {
    UiNode::new(NodeId::new(0, utils::stable_hash(label)), label, kind)
}

/// Nests in the input `input` of the placement of `owner` a placement of `scene` labelled `label`,
/// fed from its output `output`, as a scene picked for the input is: its id.
fn nest(
    owner: &mut UiNode,
    input: &str,
    (scene, label): (SceneId, &str),
    output: &str,
) -> Result<ScenePlacementId> {
    let input = SlotId::new(input)?;
    let id = owned_id(Producer::UiNode(owner.id()), &input, scene);
    let placement = Placement::new(
        id,
        label,
        Placed::Scene(scene, PlacedAs::Scene),
        CompileTimeValues::new(),
    );
    let nested = NestedUiPlacement {
        output: SlotId::new(output)?,
        placement,
    };
    let owner_placement = (owner.placement_mut())
        .ok_or_else(|| internal_error!("nesting a placement in a UiNode placing no scene"))?;
    owner_placement.nested.insert(input, nested);
    Ok(id)
}

/// From the output `output` of the UiNode at `from` into the input `input` of the one at `to`.
fn wire(from: usize, output: &str, to: usize, input: &str) -> Result<UiConnection> {
    UiConnection::new(UiNodeIndex(from), output, UiNodeIndex(to), input)
}

/// The Input `label`, of a Number.
fn number_input(label: &str) -> Result<InputDeclaration> {
    Ok(InputDeclaration {
        id: SlotId::new(label)?,
        label: label.to_owned(),
        slot_type: SlotType::single(ValueType::Number),
        editing_spec: EditingSpec::default(),
        archetype_part: None,
    })
}

/// The Value UiNode `label`, of a Number.
fn number_value(label: &str) -> ValueDeclaration {
    ValueDeclaration {
        label: label.to_owned(),
        slot_type: SlotType::single(ValueType::Number),
        editing_spec: EditingSpec::default(),
    }
}

/// The Output `image`, of `slot_type`.
fn image_output(slot_type: SlotType) -> Result<OutputDeclaration> {
    Ok(OutputDeclaration {
        id: SlotId::new("image")?,
        label: "image".to_owned(),
        slot_type,
        archetype_part: None,
    })
}

/// The image Output UiNode, of colours.
fn image_output_node() -> Result<UiNode> {
    let output = image_output(SlotType::Leaf(LeafType::IMAGE))?;
    Ok(ui_node("image", StoredKind::Output(output)))
}

/// The scene [`into_isf`] wires into its ISF.
const INTO_ISF_SOURCE: SceneId = SceneId::from_raw(1);

/// The output `output` of `source`, the scene [`INTO_ISF_SOURCE`], wired into the image input
/// `inputImage` of the ISF at `isf` (from the tests' folder), shown through an image Output.
fn into_isf(source: Scene, output: &str, isf: &str) -> Result<Project> {
    let isf_id = SceneId::from_raw(2);
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(source);
    scenes.insert_keeping_compiles(copied_scene(isf_id, isf)?);
    let graph = UiGraph::new(
        SceneId::from_raw(0),
        vec![
            ui_node("source", StoredKind::placing_scene(INTO_ISF_SOURCE)),
            ui_node("isf", StoredKind::placing_scene(isf_id)),
            image_output_node()?,
        ],
        vec![
            wire(0, output, 1, "input_image")?,
            wire(1, "image", 2, GRAPH_UI_NODE_PIN)?,
        ],
    );
    Ok(Project {
        graph,
        shown: UiNodeIndex(2),
        scenes,
        authored: Authored::default(),
    })
}

/// The file at `path` (from the tests' folder), as a project copies it, as the scene `id`.
fn copied_scene(id: SceneId, path: &str) -> Result<Scene> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
    let source = SceneCopySource::read(&path)?;
    Ok(Scene::from_source(
        id,
        utils::display_filename(&path),
        SceneHashes::of_whole_source(source.version_hash()),
        source.with_modules(SharedModuleResolver::none()),
    ))
}

/// The shipped Brick named `name`, as a project copies it, as the scene `id`.
fn shipped_brick(id: SceneId, name: &str) -> Result<Scene> {
    let source = BrickText::read(&shipped_brick_path(name))?;
    Ok(Scene::from_source(
        id,
        name,
        SceneHashes::of_whole_source(utils::stable_hash(source.text())),
        source.with_modules(shipped_modules()),
    ))
}

/// Adds to `scenes` the shipped Brick named `name` as the scene `id`, with a copy of each default
/// function its inputs place, and of theirs, as a project copies them along with it.
fn add_shipped_brick(scenes: &mut Scenes, id: SceneId, name: &str) -> Result<()> {
    let scene = shipped_brick(id, name)?;
    let copies = add_default_function_copies(scenes, &scene)?;
    scenes.insert_keeping_compiles(scene.with_owned_entry_copies(copies));
    Ok(())
}

/// Adds to `scenes` a copy of each shipped entry `scene`'s inputs place as their default
/// functions, each the scene of an id of its own, derived from the entry's: the copies `scene`
/// resolves them to.
fn add_default_function_copies(
    scenes: &mut Scenes,
    scene: &Scene,
) -> Result<BTreeMap<LibraryEntryId, SceneId>> {
    let mut copies = BTreeMap::new();
    let interface = scene.interface().ready_or_error()?;
    for default in (interface.inputs.iter()).filter_map(|input| input.default_function.as_ref()) {
        for entry in default.entries() {
            let [id] = entry.path() else {
                return Err(internal_error!(
                    "the default function '{entry}' is no shipped Brick"
                ));
            };
            let copy = SceneId::from_raw(utils::stable_hash(&entry.to_string()));
            let default = shipped_brick(copy, id.as_str())?;
            let nested = add_default_function_copies(scenes, &default)?;
            scenes.insert_keeping_compiles(default.with_owned_entry_copies(nested));
            copies.insert(entry.clone(), copy);
        }
    }
    Ok(copies)
}

/// Where the shipped Brick named `name` is, in whichever of the library's folders: they are for
/// developers to browse, and nothing reads them.
fn shipped_brick_path(name: &str) -> PathBuf {
    let file_name = format!("{name}.clbbrick");
    let library = Path::new(env!("CARGO_MANIFEST_DIR")).join("../apps/editor/res/Library");
    (std::fs::read_dir(&library).expect("the shipped library is a folder"))
        .filter_map(|folder| Some(folder.ok()?.path().join(&file_name)))
        .find(|path| path.is_file())
        .unwrap_or_else(|| panic!("no shipped Brick is named '{name}'"))
}
