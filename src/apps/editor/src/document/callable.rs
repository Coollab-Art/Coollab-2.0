//! The `CallableScene` of each scene of the project, which the UiNodes
//! placing it call: derived, never stored. One read from a file, built in,
//! or an authored table is derived from its source and the assets it reads
//! (a table's columns, never its cells), again when either changes, so an
//! image relinked under an ISF is read anew, and the scene compiles again
//! the next time a graph placing it is built. A graph scene is derived from
//! its projected graph (`GraphScene`), again when it changes or a scene it
//! places is derived again, after the projection.

use super::store::StoredScene;
use super::{Asset, AssetId, Document, NodeId, SceneId, SceneSource};
use coollab_formats::GraphScene;
use coollab_scenes::FormatSource;
use runtime::TableId;
use scene_format::{CallableScene, CallableScenes, FileOnDisk};
use std::borrow::Cow;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::hash::Hash;
use utils::{Error, OptionExt, Result, internal_error, session_hash_with, user_error};

/// A hash of what a scene's `CallableScene` is derived from: its name, its source,
/// and of each asset it reads what the derived scene reads - where its file
/// is, its bytes' hash and its revision, bumped by a new file or a relink.
/// Not where the file is copied in from, nor who refreshed it: finishing a
/// copy changes neither what the scene reads nor its compile.
fn source_hash(
    name: &str,
    source: &FormatSource<AssetId>,
    assets: &BTreeMap<AssetId, Asset>,
) -> u64 {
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
    source: &FormatSource<AssetId>,
    assets: &BTreeMap<AssetId, Asset>,
    source_hash: u64,
) -> CallableScene {
    let loaded = locate_on_disk(name, source, assets).and_then(|on_disk| {
        let scene = CallableScene::from_source(id, name, source_hash, on_disk);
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
    source: &FormatSource<AssetId>,
    assets: &BTreeMap<AssetId, Asset>,
) -> Result<FormatSource<FileOnDisk>> {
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

/// Brings `callable_scenes` in line with the scenes read from files, built
/// in, or authored tables among `stored`, each derived against `assets`
/// again when what it is derived from moved: the ids whose scene changed,
/// gone ones included, for the UiNodes placing them to read their pins anew.
pub(super) fn refresh_callable_scenes(
    callable_scenes: &mut CallableScenes,
    stored: &BTreeMap<SceneId, StoredScene>,
    assets: &BTreeMap<AssetId, Asset>,
) -> BTreeSet<SceneId> {
    let mut changed = remove_gone_scenes(callable_scenes, stored);
    for (id, scene) in stored {
        let source = match &scene.source {
            SceneSource::Format(source) => Cow::Borrowed(source),
            SceneSource::AuthoredTable(table) => {
                Cow::Owned(FormatSource::Table(table.source(table_id(*id))))
            }
            SceneSource::Graph(_) => continue,
        };
        let source = source.as_ref();
        let source_hash = source_hash(&scene.name, source, assets);
        if callable_scenes
            .get(*id)
            .is_ok_and(|known| known.source_hash() == source_hash)
        {
            continue;
        }
        callable_scenes.insert(derive_scene(*id, &scene.name, source, assets, source_hash));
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
pub fn derive_callable_scenes(loro: &loro::LoroDoc) -> Result<CallableScenes> {
    let scenes = super::store::scenes(loro)?;
    let assets = super::store::assets(loro)?;
    let mut callable_scenes = CallableScenes::new();
    refresh_callable_scenes(&mut callable_scenes, &scenes, &assets);
    Ok(callable_scenes)
}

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
    pub(super) fn refresh_graph_scenes(
        &mut self,
        touched: Option<&BTreeSet<SceneId>>,
    ) -> Result<BTreeSet<NodeId>> {
        let graphs: Vec<SceneId> = self.graph_scenes().map(|(id, _, _)| id).collect();
        let (order, _) =
            utils::producers_first(graphs.iter().copied(), |id| self.graphs_placed_by(id));
        let mut derived_again = BTreeSet::new();
        let mut changed_nodes = BTreeSet::new();
        for id in order {
            let refreshed = self.refresh_nodes_placing(id, &derived_again)?;
            let is_candidate = touched.is_none_or(|touched| touched.contains(&id))
                || !refreshed.is_empty()
                || self.callable_scenes.get(id).is_err();
            changed_nodes.extend(refreshed);
            if !is_candidate {
                continue;
            }
            let derived = self.derive_graph_scene(id)?;
            if self
                .callable_scenes
                .get(id)
                .is_ok_and(|known| known.source_hash() == derived.source_hash())
            {
                continue;
            }
            self.callable_scenes.insert(derived);
            derived_again.insert(id);
        }
        // In a cycle, the scenes have no order: one placing another derived
        // after it reads its pins anew now. Its own scene does not load
        // whatever its pins, so it needs no deriving again.
        for &id in &graphs {
            if self.cycle_through(id).is_some() {
                changed_nodes.extend(self.refresh_nodes_placing(id, &derived_again)?);
            }
        }
        Ok(changed_nodes)
    }

    /// The UiNodes of the graph scene `id` placing one of `scenes`, their
    /// pins read anew, and then its wires and bindings: the UiNodes whose
    /// pins or wires changed.
    fn refresh_nodes_placing(
        &mut self,
        id: SceneId,
        scenes: &BTreeSet<SceneId>,
    ) -> Result<BTreeSet<NodeId>> {
        if scenes.is_empty() {
            return Ok(BTreeSet::new());
        }
        let callable_scenes = &self.callable_scenes;
        let Some(SceneSource::Graph(graph)) =
            self.scenes.get_mut(&id).map(|scene| &mut scene.source)
        else {
            return Err(internal_error!("scene {id} is not a graph"));
        };
        let mut refreshed = BTreeSet::new();
        for (node_id, node) in graph.graph.nodes_mut() {
            if node
                .payload
                .scenes()
                .iter()
                .any(|scene| scenes.contains(scene))
            {
                node.payload.refresh_from_scene(callable_scenes, node_id);
                refreshed.insert(node_id);
            }
        }
        if !refreshed.is_empty() {
            refreshed.extend(graph.project_wires_and_bindings()?);
        }
        Ok(refreshed)
    }

    /// The graph scenes the UiNodes of the graph scene `id` run.
    fn graphs_placed_by(&self, id: SceneId) -> Vec<SceneId> {
        let Some(graph) = self.scene_graph(id) else {
            return Vec::new();
        };
        let placed: BTreeSet<SceneId> = graph
            .nodes()
            .flat_map(|(_, node)| node.payload.scenes())
            .filter(|scene| self.scene_graph(*scene).is_some())
            .collect();
        placed.into_iter().collect()
    }

    /// The `CallableScene` of the graph scene `id`, against the scenes as
    /// `callable_scenes` holds them now: what a UiNode placing it calls. Its
    /// source hash covers its graph and the source hash of each scene it
    /// runs, so it is derived again when one of those is.
    fn derive_graph_scene(&self, id: SceneId) -> Result<CallableScene> {
        let name = self
            .scene(id)
            .with_internal_context(|| format!("deriving scene {id}, which is not there"))?
            .name()
            .to_owned();
        if let Some(cycle) = self.cycle_through(id) {
            let source_hash = session_hash_with(|hasher| (&name, &cycle).hash(hasher));
            let error = self.cycle_error(id, &cycle);
            return Ok(CallableScene::unloadable(id, name, source_hash, error));
        }
        let (ui_graph, _) = self.to_ui_graph(id)?;
        let runs: BTreeSet<SceneId> = ui_graph
            .nodes
            .iter()
            .flat_map(|node| node.kind.scenes())
            .collect();
        let source_hash = session_hash_with(|hasher| {
            name.hash(hasher);
            ui_graph.hash(hasher);
            for scene in &runs {
                scene.hash(hasher);
                self.callable_scenes
                    .get(*scene)
                    .ok()
                    .map(CallableScene::source_hash)
                    .hash(hasher);
            }
        });
        let source = GraphScene::new(ui_graph, self.callable_scenes.clone());
        Ok(CallableScene::from_source(id, name, source_hash, source))
    }

    /// The graph scenes leading from `id` back to it, each placing the next:
    /// `[id]` for one placing itself; `None` when `id` is in no cycle.
    fn cycle_through(&self, id: SceneId) -> Option<Vec<SceneId>> {
        // Breadth first, so the shortest cycle is named.
        let mut reached_from: BTreeMap<SceneId, SceneId> = BTreeMap::new();
        let mut frontier = vec![id];
        while !frontier.is_empty() {
            let mut next = Vec::new();
            for scene in frontier {
                for placed in self.graphs_placed_by(scene) {
                    if placed == id {
                        let mut cycle = vec![scene];
                        while let Some(&before) =
                            cycle.last().and_then(|last| reached_from.get(last))
                        {
                            cycle.push(before);
                        }
                        cycle.reverse();
                        return Some(cycle);
                    }
                    if let Entry::Vacant(entry) = reached_from.entry(placed) {
                        entry.insert(scene);
                        next.push(placed);
                    }
                }
            }
            frontier = next;
        }
        None
    }

    /// Why the graph scene `id`, in `cycle` ([`Self::cycle_through`]), does
    /// not load.
    fn cycle_error(&self, id: SceneId, cycle: &[SceneId]) -> Error {
        let error = match cycle.get(1..).unwrap_or_default() {
            [] => user_error!("the scene {} places itself", self.quoted_name(id)),
            through => {
                let through: Vec<String> = through
                    .iter()
                    .map(|scene| self.quoted_name(*scene))
                    .collect();
                user_error!(
                    "the scene {} places itself, through {}",
                    self.quoted_name(id),
                    through.join(", then ")
                )
            }
        };
        error.fix("remove one of the nodes placing a scene of the cycle")
    }

    /// Errs, as the user's, when a UiNode of the graph scene `scene` running
    /// `runs` would place `scene` itself, directly or through other graph
    /// scenes: no scene can run inside itself.
    pub(super) fn verify_places_no_cycle(&self, scene: SceneId, runs: &[SceneId]) -> Result<()> {
        for &placed in runs {
            if placed == scene {
                return Err(user_error!(
                    "the scene {} cannot place itself",
                    self.quoted_name(scene)
                )
                .fix("place another scene"));
            }
            let Some(path) = self.path_between(placed, scene) else {
                continue;
            };
            let through: Vec<String> = path
                .get(1..path.len().saturating_sub(1))
                .unwrap_or_default()
                .iter()
                .map(|scene| self.quoted_name(*scene))
                .collect();
            let through = match through.is_empty() {
                true => String::new(),
                false => format!(", through {}", through.join(", then ")),
            };
            return Err(user_error!(
                "{} cannot be placed in {}, which it places{through}",
                self.quoted_name(placed),
                self.quoted_name(scene),
            )
            .fix("place another scene"));
        }
        Ok(())
    }

    /// The name of the scene `id`, quoted: `'Blur'`.
    fn quoted_name(&self, id: SceneId) -> String {
        self.scene(id)
            .map_or_else(|| "?".to_owned(), |scene| format!("'{}'", scene.name()))
    }

    /// The graph scenes from `from` to `to`, each placing the next, both
    /// included; `None` when `from` places `to` through no graph.
    fn path_between(&self, from: SceneId, to: SceneId) -> Option<Vec<SceneId>> {
        let mut reached_from: BTreeMap<SceneId, SceneId> = BTreeMap::new();
        let mut frontier = vec![from];
        while !frontier.is_empty() {
            let mut next = Vec::new();
            for scene in frontier {
                for placed in self.graphs_placed_by(scene) {
                    if reached_from.contains_key(&placed) || placed == from {
                        continue;
                    }
                    reached_from.insert(placed, scene);
                    if placed == to {
                        let mut path = vec![to];
                        while let Some(&before) =
                            path.last().and_then(|last| reached_from.get(last))
                        {
                            path.push(before);
                        }
                        path.reverse();
                        return Some(path);
                    }
                    next.push(placed);
                }
            }
            frontier = next;
        }
        None
    }
}

/// The id the tables store knows the authored table `scene` by.
pub fn table_id(scene: SceneId) -> TableId {
    TableId::from_raw(scene.raw())
}

#[cfg(test)]
mod tests {
    use super::super::{Document, Edit, PortableScene, new_scene_id};
    use coollab_formats::BuiltInSource;
    use coollab_scenes::FormatSource;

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
            source: FormatSource::BuiltIn(BuiltInSource {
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
        use super::super::super::test_support::*;
        use super::super::super::*;
        use coollab_formats::ui_graph::{UiNodeIndex, build_preview_graph};
        use coollab_formats::{InputDeclaration, OutputDeclaration, PIN};
        use egui::Pos2;
        use egui_noodle::{InPin, OutPin, Wire};
        use glsl_utils::NAGA_STACK_SIZE;
        use slots::prelude::{NumberMetadata, ValueMetadata};
        use slots::{SlotId, SlotType, TypeKind};
        use tasks::{Config, Tasks};

        fn new_graph(document: &mut Document, name: &str) -> SceneId {
            let id = new_scene_id().unwrap();
            Edit::AddScene {
                id,
                name: name.to_owned(),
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
                authored: kind,
                pos: Pos2::ZERO,
            }
            .apply(document)
            .unwrap();
            id
        }

        fn image_input(label: &str) -> UiNodeKind {
            UiNodeKind::Input(InputDeclaration {
                id: SlotId::new(label).unwrap(),
                label: label.to_owned(),
                slot_type: SlotType::IMAGE,
                editing_spec: None,
            })
        }

        fn image_output(label: &str) -> UiNodeKind {
            UiNodeKind::Output(OutputDeclaration {
                id: SlotId::new(label).unwrap(),
                label: label.to_owned(),
                slot_type: SlotType::IMAGE,
            })
        }

        /// The one pin of an Input UiNode, or of an Output one.
        fn input_pin(node: NodeId) -> OutPin<NodeId> {
            OutPin {
                node,
                output: output_id(PIN),
            }
        }

        fn output_pin(node: NodeId) -> InPin<NodeId> {
            InPin {
                node,
                input: input_id(PIN),
            }
        }

        /// A graph scene taking an image `source`, which it gives on as
        /// `image` through `post.fs`; and its Input UiNode.
        fn post_scene(document: &mut Document, minter: &mut NodeIdMinter) -> (SceneId, NodeId) {
            let scene = new_graph(document, "Post scene");
            let input = add(document, minter, scene, image_input("source"));
            let post_fs = scene_authored(document, "post.fs");
            let post = add(document, minter, scene, post_fs);
            let output = add(document, minter, scene, image_output("image"));
            add_wire(
                document,
                Wire {
                    from: input_pin(input),
                    to: super::super::super::test_support::input(post, "input_image"),
                },
            );
            add_wire(
                document,
                Wire {
                    from: super::super::super::test_support::image_output(post),
                    to: output_pin(output),
                },
            );
            (scene, input)
        }

        /// What the preview of `node` compiles to, built against the
        /// document's scenes.
        fn compile_preview(document: &Document, node: NodeId) -> utils::Result<()> {
            let (ui_graph, ids) = document.to_ui_graph(document.scene_of(node).unwrap())?;
            let previewed = UiNodeIndex(ids.iter().position(|id| *id == node).unwrap());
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
                UiNodeKind::Scene(SceneNode::new(child)),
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
                UiNodeKind::Scene(SceneNode::new(child)),
            );
            add_wire(&mut document, wire(generator, placed, "source"));

            let UiNodeKind::Input(mut declaration) =
                document.node(input).unwrap().payload.kind().clone()
            else {
                panic!("the input is an Input UiNode");
            };
            declaration.label = "Picture".to_owned();
            Edit::SetAuthored {
                id: input,
                authored: UiNodeKind::Input(declaration),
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
                authored: UiNodeKind::Scene(SceneNode::new(child)),
                pos: Pos2::ZERO,
            }
            .apply(&mut document);
            assert_eq!(in_itself.unwrap_err().kind(), utils::ErrorKind::User);

            add(
                &mut document,
                &mut minter,
                parent,
                UiNodeKind::Scene(SceneNode::new(child)),
            );
            let through_its_child = Edit::AddNode {
                id: minter.mint(),
                scene: child,
                authored: UiNodeKind::Scene(SceneNode::new(parent)),
                pos: Pos2::ZERO,
            }
            .apply(&mut document);
            let error = through_its_child.unwrap_err();
            assert_eq!(error.kind(), utils::ErrorKind::User);
            assert!(error.to_string().contains("Post scene"));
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
                UiNodeKind::Scene(SceneNode::new(second)),
            );
            add(
                &mut peer,
                &mut minter,
                second,
                UiNodeKind::Scene(SceneNode::new(first)),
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
                editing_spec: Some(ValueMetadata::Number(NumberMetadata::default())),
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
            Edit::SetAuthored {
                id: input,
                authored: UiNodeKind::Input(relabelled),
            }
            .apply(&mut document)
            .unwrap();
            let default_changed = InputDeclaration {
                editing_spec: Some(ValueMetadata::Number(NumberMetadata {
                    default: 0.5,
                    ..NumberMetadata::default()
                })),
                ..declaration
            };
            Edit::SetAuthored {
                id: input,
                authored: UiNodeKind::Input(default_changed),
            }
            .apply(&mut peer)
            .unwrap();
            document.import(&[peer.export()]).unwrap();

            let UiNodeKind::Input(merged) = document.node(input).unwrap().payload.kind() else {
                panic!("the UiNode is an Input");
            };
            assert_eq!(merged.label, "Speed");
            assert!(matches!(
                &merged.editing_spec,
                Some(ValueMetadata::Number(NumberMetadata { default, .. })) if *default == 0.5
            ));
        }
    }
}
