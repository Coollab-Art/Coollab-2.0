//! The `CallableScene` of each scene of the project, which the UiNodes
//! placing it call: derived, never stored. One read from a file, built in,
//! or an authored table is derived from its source and the assets it reads
//! (a table's columns, never its cells), again when either changes, so an
//! image relinked under an ISF is read anew, and the scene compiles again
//! the next time a graph placing it is built. A graph scene is derived from
//! its projected graph (`GraphScene`), again when it changes or a scene it
//! places is derived again, after the projection.

use super::store::StoredScene;
use super::{Asset, AssetId, Document, EntrySource, NodeId, SceneId};
use coollab_formats::{GraphScene, ParticleRules, ParticleScene};
use coollab_scenes::CopySource;
use runtime::TableId;
use scene_format::{CallableScene, CallableScenes, FileOnDisk, SceneHashes};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::hash::Hash;
use std::sync::Arc;
use utils::{Error, OptionExt, Result, internal_error, session_hash_with, user_error};

/// A hash of what a scene's `CallableScene` is derived from: its name, its source,
/// and of each asset it reads what the derived scene reads - where its file
/// is, its bytes' hash and its revision, bumped by a new file or a relink.
/// Not where the file is copied in from, nor who refreshed it: finishing a
/// copy changes neither what the scene reads nor its compile.
fn source_hash(name: &str, source: &CopySource<AssetId>, assets: &BTreeMap<AssetId, Asset>) -> u64 {
    session_hash_with(|hasher| {
        name.hash(hasher);
        source.hash(hasher);
        for (_, id) in source.files_by_name() {
            assets
                .get(id)
                .map(|asset| (asset.path(*id), asset.content_hash, asset.revision))
                .hash(hasher);
        }
    })
}

/// The scene a UiNode calls, its files located on disk from the project's
/// `assets` - none read here, so it is cheap for an image, and only parses
/// for an ISF: its compile waits for a graph placing it. A scene that does
/// not load says so on the UiNodes placing it.
fn derive_scene(
    id: SceneId,
    name: &str,
    source: &CopySource<AssetId>,
    assets: &BTreeMap<AssetId, Asset>,
    source_hash: u64,
) -> CallableScene {
    let loaded = locate_on_disk(name, source, assets).and_then(|on_disk| {
        let scene = CallableScene::from_source(
            id,
            name,
            SceneHashes::of_whole_source(source_hash),
            on_disk,
        );
        scene.interface()?;
        Ok(scene)
    });
    loaded.unwrap_or_else(|error| {
        let error = error
            .context(format!("the scene '{name}' does not load"))
            .fix("update it from where it came from, if that has a version that loads");
        CallableScene::unloadable(id, name, source_hash, error)
    })
}

/// `source`, each of its files located at the project's asset.
fn locate_on_disk(
    name: &str,
    source: &CopySource<AssetId>,
    assets: &BTreeMap<AssetId, Asset>,
) -> Result<CopySource<FileOnDisk>> {
    source.try_map_files(|file_name, id| {
        let asset = assets.get(id).ok_or_else(|| {
            internal_error!("the file '{file_name}' of '{name}' is not in the project")
        })?;
        Ok(FileOnDisk {
            path: asset.path(*id),
            content_hash: asset.content_hash,
        })
    })
}

/// What is derived of a project's copies and tables: the `CallableScene` of
/// each - a particle rule's too, whose pins a Rule UiNode reads off it as a
/// UiNode placing a scene does - and each particle rule reflected, which a
/// particle scene compiles.
#[derive(Clone, Default)]
pub struct DerivedEntries {
    pub scenes: CallableScenes,
    pub rules: ParticleRules,
}

/// Brings `derived` in line with the copies and authored tables among
/// `stored`, each derived against `assets` again when what it is derived
/// from moved: the ids whose entry changed, gone ones included, for the
/// UiNodes placing them to read their pins anew.
pub(super) fn refresh_callable_scenes(
    derived: &mut DerivedEntries,
    stored: &BTreeMap<SceneId, StoredScene>,
    assets: &BTreeMap<AssetId, Asset>,
) -> BTreeSet<SceneId> {
    let DerivedEntries {
        scenes: callable_scenes,
        rules,
    } = derived;
    rules.retain(|id, _| stored.contains_key(id));
    let mut changed = remove_gone_scenes(callable_scenes, stored);
    for (id, scene) in stored {
        let source = match &scene.source {
            EntrySource::Copy(source) => Cow::Borrowed(source),
            EntrySource::AuthoredTable(table) => {
                Cow::Owned(CopySource::Table(table.source(table_id(*id))))
            }
            EntrySource::Graph(_) | EntrySource::Particles { .. } => continue,
        };
        let source = source.as_ref();
        let source_hash = source_hash(&scene.name, source, assets);
        if callable_scenes
            .get(*id)
            .is_ok_and(|known| known.source_hash() == source_hash)
        {
            continue;
        }
        callable_scenes.insert_keeping_compiles(derive_scene(
            *id,
            &scene.name,
            source,
            assets,
            source_hash,
        ));
        if let CopySource::ParticleRule(rule) = source {
            // TODO(Particles) reflected twice, for its pins and here: once, its
            // pins read off its reflection.
            let reflected = rule.reflect().map(Arc::new).map_err(|error| {
                error
                    .context(format!("the rule '{}' does not load", scene.name))
                    .fix("update it from where it came from, if that has a version that loads")
            });
            rules.insert(*id, reflected);
        }
        changed.insert(*id);
    }
    changed
}

/// Removes from `callable_scenes` the scenes `stored` no longer holds, and
/// returns their ids. A built-in scene goes only with the project's scene
/// naming it.
fn remove_gone_scenes(
    callable_scenes: &mut CallableScenes,
    stored: &BTreeMap<SceneId, StoredScene>,
) -> BTreeSet<SceneId> {
    let gone: BTreeSet<SceneId> = callable_scenes
        .ids()
        .filter(|id| !stored.contains_key(id))
        .collect();
    for id in &gone {
        callable_scenes.remove(*id);
    }
    gone
}

/// Every scene read from a file, built in or an authored table `loro`
/// holds, derived: what opening a project does off the UI thread, so the
/// first projection finds them all up to date. The graph scenes are derived
/// by the projection, from its graphs: cheap, their compile left for later.
pub fn derive_callable_scenes(loro: &loro::LoroDoc) -> Result<DerivedEntries> {
    let scenes = super::store::scenes(loro)?;
    let assets = super::store::assets(loro)?;
    let mut derived = DerivedEntries::default();
    refresh_callable_scenes(&mut derived, &scenes, &assets);
    Ok(derived)
}

/// Which graph scenes the UiNodes of each graph scene run, by the graph
/// holding them.
pub(super) type Placements = BTreeMap<SceneId, Vec<SceneId>>;

impl Document {
    /// Brings the `CallableScene` of each graph scene in line with what it
    /// holds, the scenes it places first: one whose UiNodes or wires
    /// changed - those of `touched`, or every one for `None` - or that
    /// places one derived again here, is derived again when what it is
    /// derived from moved, and the UiNodes placing it read their pins anew.
    /// A graph placing itself, directly or through others, does not load,
    /// naming the cycle: two peers' edits can merge into one, which neither
    /// edit could make (`Edit::AddNode`). Returns the UiNodes whose pins or
    /// wires changed.
    pub(super) fn refresh_authored_scenes(
        &mut self,
        touched: Option<&BTreeSet<SceneId>>,
    ) -> Result<BTreeSet<NodeId>> {
        if touched.is_some_and(BTreeSet::is_empty) {
            return Ok(BTreeSet::new());
        }
        let placements = self.placements();
        let (order, cycle_at) = utils::producers_first(placements.keys().copied(), |id| {
            placements.get(&id).cloned().unwrap_or_default()
        });
        // Each scene in a cycle, and the cycle it is in.
        let cycles: BTreeMap<SceneId, Vec<SceneId>> = match cycle_at {
            Some(_) => placements
                .keys()
                .filter_map(|&id| Some((id, placement_path(&placements, id, id)?)))
                .collect(),
            None => BTreeMap::new(),
        };
        let mut derived_again = BTreeSet::new();
        let mut changed_nodes = BTreeSet::new();
        for id in order {
            let refreshed = self.refresh_ui_nodes_of(id, &derived_again)?;
            let cycle = cycles.get(&id);
            // One in a cycle, though untouched, may have been derived before
            // the cycle was made: whichever of its scenes the walk meets
            // first, each does not load.
            let may_have_changed = touched.is_none_or(|touched| touched.contains(&id))
                || !refreshed.is_empty()
                || self.callable_scenes.get(id).is_err()
                || cycle.is_some();
            changed_nodes.extend(refreshed);
            if !may_have_changed {
                continue;
            }
            if let Some(derived) = self.derive_graph_scene_again(id, cycle)? {
                self.callable_scenes.insert_keeping_compiles(derived);
                derived_again.insert(id);
            }
        }
        // In a cycle, the scenes have no order: one placing another derived
        // after it reads its pins anew now. Its own scene does not load
        // whatever its pins, so it needs no deriving again.
        for &id in cycles.keys() {
            changed_nodes.extend(self.refresh_ui_nodes_of(id, &derived_again)?);
        }
        Ok(changed_nodes)
    }

    /// The UiNodes of the graph scene `graph` running one of `placing`,
    /// their pins read anew, and then its wires and bindings: the UiNodes
    /// whose pins or wires changed.
    fn refresh_ui_nodes_of(
        &mut self,
        graph: SceneId,
        placing: &BTreeSet<SceneId>,
    ) -> Result<BTreeSet<NodeId>> {
        if placing.is_empty() {
            return Ok(BTreeSet::new());
        }
        let callable_scenes = &self.callable_scenes;
        let Some(EntrySource::Graph(source) | EntrySource::Particles { graph: source, .. }) =
            self.scenes.get_mut(&graph).map(|scene| &mut scene.source)
        else {
            return Err(internal_error!("scene {graph} is not a graph"));
        };
        let mut refreshed = BTreeSet::new();
        for (node_id, node) in source.graph.nodes_mut() {
            if node
                .payload
                .entries()
                .iter()
                .any(|entry| placing.contains(entry))
            {
                node.payload.refresh_from_scene(callable_scenes, node_id);
                refreshed.insert(node_id);
            }
        }
        if !refreshed.is_empty() {
            refreshed.extend(source.project_wires_and_bindings()?);
        }
        Ok(refreshed)
    }

    /// The graph scenes the UiNodes of each graph scene run, read once for
    /// a walk across them.
    pub(super) fn placements(&self) -> Placements {
        self.authored_scenes()
            .map(|(id, _, source)| {
                let placed: BTreeSet<SceneId> = source
                    .graph()
                    .nodes()
                    .flat_map(|(_, node)| node.payload.scenes())
                    .filter(|scene| self.scene_graph(*scene).is_some())
                    .collect();
                (id, placed.into_iter().collect())
            })
            .collect()
    }

    /// The `CallableScene` of the graph scene `id`, against the scenes as
    /// `callable_scenes` holds them now: what a UiNode placing it calls,
    /// unloadable when it is in `cycle` ([`placement_path`] from it back to
    /// it). `None` when the one held is derived from the same: its source
    /// hash covers its graph and the source hash of each scene it runs, so
    /// it is derived again when one of those is. Its compile hash leaves out
    /// what only its interface reads (`UiGraph::interface_only_hash`: its
    /// editing specs, its Inputs' defaults), so editing one compiles
    /// nothing again (`CallableScenes::insert_keeping_compiles`).
    fn derive_graph_scene_again(
        &self,
        id: SceneId,
        cycle: Option<&Vec<SceneId>>,
    ) -> Result<Option<CallableScene>> {
        let name = self
            .scene(id)
            .with_internal_context(|| format!("deriving scene {id}, which is not there"))?
            .name()
            .to_owned();
        let is_known = |source_hash: u64| {
            self.callable_scenes
                .get(id)
                .is_ok_and(|known| known.source_hash() == source_hash)
        };
        if let Some(cycle) = cycle {
            let source_hash = session_hash_with(|hasher| (&name, cycle).hash(hasher));
            if is_known(source_hash) {
                return Ok(None);
            }
            let error = self.cycle_error(id, cycle);
            return Ok(Some(CallableScene::unloadable(
                id,
                name,
                source_hash,
                error,
            )));
        }
        let ui_graph = self.to_ui_graph(id)?;
        // The rules its UiNodes place too: a changed rule derives it again.
        let runs: BTreeSet<SceneId> = ui_graph
            .nodes
            .iter()
            .flat_map(|node| node.kind.entries())
            .collect();
        let hash_of_runs = |hash_of: fn(&CallableScene) -> u64| {
            session_hash_with(|hasher| {
                for scene in &runs {
                    scene.hash(hasher);
                    self.callable_scenes
                        .get(*scene)
                        .ok()
                        .map(hash_of)
                        .hash(hasher);
                }
            })
        };
        let compile_hash = session_hash_with(|hasher| {
            (&name, ui_graph.compile_hash()).hash(hasher);
            hash_of_runs(CallableScene::compile_hash).hash(hasher);
        });
        let source_hash = session_hash_with(|hasher| {
            (compile_hash, ui_graph.interface_only_hash()).hash(hasher);
            hash_of_runs(CallableScene::source_hash).hash(hasher);
        });
        if is_known(source_hash) {
            return Ok(None);
        }
        let hashes = SceneHashes {
            source: source_hash,
            compile: compile_hash,
        };
        let scenes = self.callable_scenes.subset(runs.iter().copied());
        Ok(Some(match self.scene(id).map(|scene| &scene.source) {
            Some(EntrySource::Particles { dimension, .. }) => {
                let rules: ParticleRules = (runs.iter())
                    .filter_map(|entry| Some((*entry, self.particle_rules.get(entry)?.clone())))
                    .collect();
                let source = ParticleScene::new(ui_graph, *dimension, scenes, rules);
                CallableScene::from_source(id, name, hashes, source)
            }
            _ => CallableScene::from_source(id, name, hashes, GraphScene::new(ui_graph, scenes)),
        }))
    }

    /// Why the graph scene `id`, in `cycle` ([`placement_path`] from `id`
    /// back to it), does not load.
    fn cycle_error(&self, id: SceneId, cycle: &[SceneId]) -> Error {
        user_error!(
            "the scene {} places itself{}",
            self.quoted_name(id),
            self.through_clause(cycle)
        )
        .fix("remove one of the nodes placing a scene of the cycle")
    }

    /// Errs, as the user's, when a UiNode of the graph scene `scene` running
    /// `runs` would place `scene` itself, directly or through other graph
    /// scenes: no scene can run inside itself.
    pub(super) fn verify_places_no_cycle(&self, scene: SceneId, runs: &[SceneId]) -> Result<()> {
        let placements = self.placements();
        for &placed in runs {
            if placed == scene {
                return Err(user_error!(
                    "the scene {} cannot place itself",
                    self.quoted_name(scene)
                )
                .fix("place another scene"));
            }
            let Some(path) = placement_path(&placements, placed, scene) else {
                continue;
            };
            return Err(user_error!(
                "{} cannot be placed in {}, which it places{}",
                self.quoted_name(placed),
                self.quoted_name(scene),
                self.through_clause(&path),
            )
            .fix("place another scene"));
        }
        Ok(())
    }

    /// ", through 'A', then 'B'": the scenes `path` passes through between
    /// its first and its last; nothing when it passes through none.
    fn through_clause(&self, path: &[SceneId]) -> String {
        let through: Vec<String> = path
            .get(1..path.len().saturating_sub(1))
            .unwrap_or_default()
            .iter()
            .map(|scene| self.quoted_name(*scene))
            .collect();
        match through.is_empty() {
            true => String::new(),
            false => format!(", through {}", through.join(", then ")),
        }
    }

    /// The name of the scene `id`, quoted: `'Blur'`.
    fn quoted_name(&self, id: SceneId) -> String {
        self.scene(id)
            .map_or_else(|| "?".to_owned(), |scene| format!("'{}'", scene.name()))
    }
}

/// The shortest chain of graph scenes from `from` to `to`, each placing the
/// next, both included - `[id, .., id]` for a cycle through `id`; `None`
/// when `from` places `to` through none.
pub(super) fn placement_path(
    placements: &Placements,
    from: SceneId,
    to: SceneId,
) -> Option<Vec<SceneId>> {
    utils::shortest_path(from, to, |scene| {
        placements.get(&scene).cloned().unwrap_or_default()
    })
}

/// The id the tables store knows the authored table `scene` by.
pub fn table_id(scene: SceneId) -> TableId {
    TableId::from_raw(scene.raw())
}

#[cfg(test)]
mod tests {
    use super::super::{Document, Edit, PortableScene, new_scene_id};
    use coollab_formats::BuiltInSource;
    use coollab_scenes::CopySource;

    /// A project saved by a newer build names a built-in scene this one
    /// lacks: it still opens, the scene does not load, and says so on the
    /// UiNodes placing it.
    #[test]
    fn a_built_in_scene_this_build_lacks_does_not_load() {
        let mut document = Document::new();
        let id = new_scene_id().unwrap();
        let scene = PortableScene {
            name: "From the future".to_owned(),
            origin: None,
            source: CopySource::BuiltIn(BuiltInSource {
                id: "table.from_the_future".to_owned(),
            }),
        };
        Edit::AddFormatScene { id, scene }
            .apply(&mut document)
            .unwrap();
        let scene = document.callable_scenes().get(id).unwrap();
        assert!(scene.interface().is_err());
        assert!(document.interface(id).is_none());
    }

    /// Graph scenes: placed in another graph by their Input and Output
    /// UiNodes, never in themselves.
    mod graph_scenes {
        use crate::document::test_support::*;
        use crate::document::*;
        use coollab_formats::ui_graph::{UiNodeIndex, build_preview_graph};
        use coollab_formats::{GRAPH_UI_NODE_PIN, InputDeclaration, OutputDeclaration};
        use egui::Pos2;
        use egui_noodle::{InPin, OutPin, Wire};
        use glsl_utils::NAGA_STACK_SIZE;
        use slots::prelude::{NumberValue, Value};
        use slots::{EditingSpec, SlotId, SlotType, TypeKind};
        use tasks::{Config, Tasks};

        fn new_graph(document: &mut Document, name: &str) -> SceneId {
            let id = new_scene_id().unwrap();
            Edit::AddScene {
                id,
                name: name.to_owned(),
                kind: NewScene::Graph,
            }
            .apply(document)
            .unwrap();
            id
        }

        fn add(
            document: &mut Document,
            minter: &mut NodeIdMinter,
            scene: SceneId,
            kind: UiNodeKind,
        ) -> NodeId {
            let id = minter.mint();
            Edit::AddNode {
                id,
                scene,
                kind,
                pos: Pos2::ZERO,
            }
            .apply(document)
            .unwrap();
            id
        }

        fn image_input_kind(label: &str) -> UiNodeKind {
            UiNodeKind::Input(InputDeclaration {
                id: SlotId::new(label).unwrap(),
                label: label.to_owned(),
                slot_type: SlotType::RADIANCE_IMAGE,
                editing_spec: EditingSpec::default(),
            })
        }

        fn image_output_kind(label: &str) -> UiNodeKind {
            UiNodeKind::Output(OutputDeclaration {
                id: SlotId::new(label).unwrap(),
                label: label.to_owned(),
                slot_type: SlotType::RADIANCE_IMAGE,
            })
        }

        /// The one pin of an Input UiNode, its output.
        fn pin_of_input_node(node: NodeId) -> OutPin<NodeId> {
            OutPin {
                node,
                output: output_id(GRAPH_UI_NODE_PIN),
            }
        }

        /// The one pin of an Output UiNode, its input.
        fn pin_of_output_node(node: NodeId) -> InPin<NodeId> {
            InPin {
                node,
                input: input_id(GRAPH_UI_NODE_PIN),
            }
        }

        /// A graph scene taking an image `source`, which it gives on as
        /// `image` through `post.fs`; and its Input UiNode.
        fn post_scene(document: &mut Document, minter: &mut NodeIdMinter) -> (SceneId, NodeId) {
            let scene = new_graph(document, "Post scene");
            let source = add(document, minter, scene, image_input_kind("source"));
            let post_fs = scene_kind(document, "post.fs");
            let post = add(document, minter, scene, post_fs);
            let output = add(document, minter, scene, image_output_kind("image"));
            add_wire(
                document,
                Wire {
                    from: pin_of_input_node(source),
                    to: input(post, "input_image"),
                },
            );
            add_wire(
                document,
                Wire {
                    from: image_output(post),
                    to: pin_of_output_node(output),
                },
            );
            (scene, source)
        }

        /// What the preview of `node` compiles to, built against the
        /// document's scenes.
        fn compile_preview(document: &Document, node: NodeId) -> utils::Result<()> {
            let ui_graph = document.to_ui_graph(document.scene_of(node).unwrap())?;
            let previewed = UiNodeIndex(
                ui_graph
                    .nodes
                    .iter()
                    .position(|placed| placed.id == node)
                    .unwrap(),
            );
            let (graph, _) = build_preview_graph(&ui_graph, previewed, document.callable_scenes())?;
            let tasks = Tasks::new(Config {
                worker_stack_size: Some(NAGA_STACK_SIZE),
                ..Config::default()
            })?;
            let compiled = tasks.run_and_wait("compile", |task| async move {
                compiler::compile_root(Box::new(graph), &task).await
            });
            tasks.shutdown();
            compiled.map(|_| ())
        }

        /// Placed in another graph, a graph scene's UiNode draws its Input
        /// and Output UiNodes as pins, and the graph placing it compiles.
        #[test]
        fn a_graph_scene_placed_in_another_draws_its_inputs_and_outputs() {
            let (mut document, mut minter) = (Document::new(), NodeIdMinter::new().unwrap());
            let parent = scene(&mut document);
            let (child, _) = post_scene(&mut document, &mut minter);
            let generator = place(&mut document, &mut minter, "generator.fs");
            let placed = add(
                &mut document,
                &mut minter,
                parent,
                UiNodeKind::Scene(SceneCall::new(child)),
            );
            add_wire(&mut document, wire(generator, placed, "source"));

            let payload = &document.node(placed).unwrap().payload;
            let inputs: Vec<&str> = payload
                .scene_inputs()
                .map(|slot| slot.contract.id.as_str())
                .collect();
            assert_eq!(inputs, ["source"]);
            assert!(payload.image_output().is_some());
            assert_eq!(document.graph_of(placed).unwrap().wires().len(), 1);
            compile_preview(&document, placed).unwrap();
        }

        /// An input relabelled keeps its id: the wire into it in a graph
        /// placing its scene holds.
        #[test]
        fn a_relabelled_input_keeps_the_wires_into_it() {
            let (mut document, mut minter) = (Document::new(), NodeIdMinter::new().unwrap());
            let parent = scene(&mut document);
            let (child, input) = post_scene(&mut document, &mut minter);
            let generator = place(&mut document, &mut minter, "generator.fs");
            let placed = add(
                &mut document,
                &mut minter,
                parent,
                UiNodeKind::Scene(SceneCall::new(child)),
            );
            add_wire(&mut document, wire(generator, placed, "source"));

            let UiNodeKind::Input(mut declaration) =
                document.node(input).unwrap().payload.kind().clone()
            else {
                panic!("the input is an Input UiNode");
            };
            declaration.label = "Picture".to_owned();
            Edit::SetKind {
                id: input,
                kind: UiNodeKind::Input(declaration),
            }
            .apply(&mut document)
            .unwrap();

            let payload = &document.node(placed).unwrap().payload;
            let labels: Vec<&str> = payload.scene_inputs().map(|slot| slot.label()).collect();
            assert_eq!(labels, ["Picture"]);
            assert_eq!(document.graph_of(placed).unwrap().wires().len(), 1);
        }

        /// No scene runs inside itself: placing it in itself, or in a scene
        /// it places, is refused, naming the scenes.
        #[test]
        fn a_scene_placing_itself_is_refused() {
            let (mut document, mut minter) = (Document::new(), NodeIdMinter::new().unwrap());
            let parent = scene(&mut document);
            let (child, _) = post_scene(&mut document, &mut minter);
            let in_itself = Edit::AddNode {
                id: minter.mint(),
                scene: child,
                kind: UiNodeKind::Scene(SceneCall::new(child)),
                pos: Pos2::ZERO,
            }
            .apply(&mut document);
            assert_eq!(in_itself.unwrap_err().kind(), utils::ErrorKind::User);

            add(
                &mut document,
                &mut minter,
                parent,
                UiNodeKind::Scene(SceneCall::new(child)),
            );
            let through_its_child = Edit::AddNode {
                id: minter.mint(),
                scene: child,
                kind: UiNodeKind::Scene(SceneCall::new(parent)),
                pos: Pos2::ZERO,
            }
            .apply(&mut document);
            let error = through_its_child.unwrap_err();
            assert_eq!(error.kind(), utils::ErrorKind::User);
            assert!(document.graphs_placeable_in(child).is_empty());
        }

        /// Two peers each placing one scene in the other merge into a
        /// cycle neither edit could make: neither scene loads, each saying
        /// why.
        #[test]
        fn a_cycle_merged_from_two_peers_does_not_load() {
            let (mut document, mut minter) = (Document::new(), NodeIdMinter::new().unwrap());
            let first = scene(&mut document);
            let (second, _) = post_scene(&mut document, &mut minter);
            let mut peer = Document::new();
            peer.import(&[document.export()]).unwrap();

            add(
                &mut document,
                &mut minter,
                first,
                UiNodeKind::Scene(SceneCall::new(second)),
            );
            add(
                &mut peer,
                &mut minter,
                second,
                UiNodeKind::Scene(SceneCall::new(first)),
            );
            document.import(&[peer.export()]).unwrap();

            for id in [first, second] {
                let error = document
                    .callable_scenes()
                    .get(id)
                    .unwrap()
                    .interface()
                    .unwrap_err();
                assert_eq!(error.kind(), utils::ErrorKind::User);
                assert!(document.interface(id).is_none());
            }
        }

        /// Two peers editing two fields of one Input UiNode both keep
        /// theirs: what it is is stored field by field.
        #[test]
        fn two_peers_editing_two_fields_of_a_ui_node_both_keep_theirs() {
            let (mut document, mut minter) = (Document::new(), NodeIdMinter::new().unwrap());
            let scene = scene(&mut document);
            let declaration = InputDeclaration {
                id: SlotId::new("speed").unwrap(),
                label: "speed".to_owned(),
                slot_type: SlotType::single(TypeKind::Number),
                editing_spec: EditingSpec::default(),
            };
            let input = add(
                &mut document,
                &mut minter,
                scene,
                UiNodeKind::Input(declaration.clone()),
            );
            let mut peer = Document::new();
            peer.import(&[document.export()]).unwrap();

            let relabelled = InputDeclaration {
                label: "Speed".to_owned(),
                ..declaration.clone()
            };
            Edit::SetKind {
                id: input,
                kind: UiNodeKind::Input(relabelled),
            }
            .apply(&mut document)
            .unwrap();
            let ranged = InputDeclaration {
                editing_spec: EditingSpec::of_soft_range(0.0, 2.0),
                ..declaration
            };
            Edit::SetKind {
                id: input,
                kind: UiNodeKind::Input(ranged),
            }
            .apply(&mut peer)
            .unwrap();
            document.import(&[peer.export()]).unwrap();

            let UiNodeKind::Input(merged) = document.node(input).unwrap().payload.kind() else {
                panic!("the UiNode is an Input");
            };
            assert_eq!(merged.label, "Speed");
            assert_eq!(merged.editing_spec, EditingSpec::of_soft_range(0.0, 2.0));
        }

        fn number(value: f64) -> Value {
            Value::Number(NumberValue(value))
        }

        /// Placing a graph scene copies the default set on each of its
        /// Inputs onto the UiNode placing it, which then keeps it: a later
        /// change of the default leaves the scenes placed as they were.
        #[test]
        fn placing_a_graph_scene_copies_its_inputs_defaults() {
            let (mut document, mut minter) = (Document::new(), NodeIdMinter::new().unwrap());
            let parent = scene(&mut document);
            let child = new_graph(&mut document, "Child");
            let speed = add(
                &mut document,
                &mut minter,
                child,
                UiNodeKind::Input(InputDeclaration {
                    id: SlotId::new("speed").unwrap(),
                    label: "speed".to_owned(),
                    slot_type: SlotType::single(TypeKind::Number),
                    editing_spec: EditingSpec::default(),
                }),
            );
            let set_default = |document: &mut Document, value: f64| {
                Edit::SetPinValue {
                    id: speed,
                    input: own_value_input(),
                    value: Some(number(value)),
                }
                .apply(document)
                .unwrap();
            };
            set_default(&mut document, 2.0);
            let placed = add(
                &mut document,
                &mut minter,
                parent,
                UiNodeKind::Scene(SceneCall::new(child)),
            );
            let value_on_placed = |document: &Document| {
                document
                    .node(placed)
                    .unwrap()
                    .payload
                    .pin_value(input_id("speed"))
                    .cloned()
            };
            assert_eq!(value_on_placed(&document), Some(number(2.0)));

            set_default(&mut document, 5.0);
            assert_eq!(value_on_placed(&document), Some(number(2.0)));
        }
    }
}
