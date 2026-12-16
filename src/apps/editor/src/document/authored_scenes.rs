//! Which authored scenes place which, and the `Scene` of each, derived from its projected graph
//! after the scenes it places: a scene placing itself, directly or through others, does not load.

use super::{AuthoredSceneSpec, Document, EntrySource, NodeId, SceneId};
use coollab_formats::{GraphScene, ParticleScene, SwitcherScene};
use scene_format::{InterfaceState, Scene, SceneHashes};
use std::collections::{BTreeMap, BTreeSet};
use std::hash::Hash;
use std::sync::Arc;
use utils::{Error, OptionExt, Result, internal_error, session_hash_with, user_error};

/// Which authored scenes the UiNodes of each authored scene run, by the scene
/// holding them.
pub(crate) type Placements = BTreeMap<SceneId, Vec<SceneId>>;

impl Document {
    /// Brings the `Scene` of each authored scene in line with what it
    /// holds, the scenes it places first: one whose UiNodes or wires
    /// changed - those of `touched`, or every one for `None` - or that
    /// places one derived again here, is derived again when what it is
    /// derived from moved, and the UiNodes placing it read their pins anew.
    /// A graph placing itself, directly or through others, does not load,
    /// naming the cycle: two peers' edits can merge into one, which neither
    /// edit could make (`Edit::AddNode`).
    pub(super) fn refresh_authored_scenes(
        &mut self,
        touched: Option<&BTreeSet<SceneId>>,
    ) -> Result<()> {
        if touched.is_some_and(BTreeSet::is_empty) {
            return Ok(());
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
        for id in order {
            let refreshed = self.refresh_ui_nodes_of(id, &derived_again)?;
            let cycle = cycles.get(&id);
            // One in a cycle, though untouched, may have been derived before
            // the cycle was made: whichever of its scenes the walk meets
            // first, each does not load.
            let may_have_changed = touched.is_none_or(|touched| touched.contains(&id))
                || refreshed
                || self.entries.scenes.get(id).is_err()
                || cycle.is_some();
            if !may_have_changed {
                continue;
            }
            if let Some((derived, particles)) = self.derive_authored_scene_again(id, cycle)? {
                self.entries.scenes.insert_keeping_compiles(derived);
                match particles {
                    Some(particles) => self.entries.particle_scenes.insert(id, particles),
                    None => self.entries.particle_scenes.remove(&id),
                };
                derived_again.insert(id);
            }
        }
        // In a cycle, the scenes have no order: one placing another derived
        // after it reads its pins anew now. Its own scene does not load
        // whatever its pins, so it needs no deriving again.
        for &id in cycles.keys() {
            self.refresh_ui_nodes_of(id, &derived_again)?;
        }
        Ok(())
    }

    /// The UiNodes of the authored scene `graph` running one of `placing`,
    /// their pins read anew, and then its wires and bindings. Returns whether
    /// it had one.
    pub(super) fn refresh_ui_nodes_of(
        &mut self,
        graph: SceneId,
        placing: &BTreeSet<SceneId>,
    ) -> Result<bool> {
        if placing.is_empty() {
            return Ok(false);
        }
        if self.switcher(graph).is_some() {
            return Ok(self.refresh_switcher_placements(graph, placing));
        }
        let shaped: BTreeSet<NodeId> = match self
            .scenes
            .get(&graph)
            .and_then(|scene| scene.graph_source())
        {
            Some(source) => (source.graph.nodes())
                .filter(|(_, node)| {
                    (self.entries_shaping_pins_of(&node.payload.node).iter())
                        .any(|entry| placing.contains(entry))
                })
                .map(|(id, _)| id)
                .collect(),
            None => BTreeSet::new(),
        };
        let entries = &self.entries;
        let (placed_in, source) = match self.scenes.get_mut(&graph).map(|scene| &mut scene.source) {
            Some(EntrySource::Graph(source)) => (AuthoredSceneSpec::Graph, source),
            Some(EntrySource::Particles {
                graph: source,
                settings,
            }) => (AuthoredSceneSpec::Particles(*settings), source),
            Some(
                EntrySource::Switcher(_) | EntrySource::Copy(_) | EntrySource::AuthoredTable(_),
            )
            | None => {
                return Err(internal_error!("scene {graph} is not a graph"));
            }
        };
        let mut refreshed = false;
        for (node_id, node) in source.graph.nodes_mut() {
            if shaped.contains(&node_id) {
                node.payload
                    .refresh_from_entries(entries, node_id, placed_in);
                self.interfaces_read.insert(node_id);
                refreshed = true;
            }
        }
        if refreshed {
            source.project_wires_and_bindings()?;
        }
        Ok(refreshed)
    }

    /// The authored scenes the UiNodes of each authored scene run, read once for
    /// a walk across them.
    pub(crate) fn placements(&self) -> Placements {
        (self.scenes.iter())
            .filter(|(_, scene)| scene.authored_spec().is_some())
            .map(|(id, _)| {
                let placed: BTreeSet<SceneId> = (self.placements_in(*id))
                    .filter_map(|(_, placement)| placement.placed.scene())
                    .filter(|scene| {
                        (self.scene(*scene)).is_some_and(|scene| scene.authored_spec().is_some())
                    })
                    .collect();
                (*id, placed.into_iter().collect())
            })
            .collect()
    }

    /// The `Scene` of the authored scene `id`, against the entries as
    /// they are derived now: what a UiNode placing it calls, unloadable when
    /// it is in `cycle` ([`placement_path`] from it back to it). `None` when
    /// the one held is derived from the same: its source hash covers its
    /// kind, its graph and what each entry it places is derived from, so it
    /// is derived again when one of those is. Its compile hash leaves out
    /// what only its interface reads (`UiGraph::interface_only_hash`: its
    /// editing specs, its Inputs' defaults), so editing one compiles
    /// nothing again (`Scenes::insert_keeping_compiles`).
    fn derive_authored_scene_again(
        &self,
        id: SceneId,
        cycle: Option<&Vec<SceneId>>,
    ) -> Result<Option<(Scene, Option<Arc<ParticleScene>>)>> {
        let entry = self
            .scene(id)
            .with_internal_context(|| format!("deriving scene {id}, which is not there"))?;
        let name = entry.name().to_owned();
        let is_known = |source_hash: u64| {
            (self.entries.scenes.get(id)).is_ok_and(|known| known.source_hash() == source_hash)
        };
        if let Some(cycle) = cycle {
            let source_hash = session_hash_with(|hasher| (&name, cycle).hash(hasher));
            if is_known(source_hash) {
                return Ok(None);
            }
            let error = self.cycle_error(id, cycle);
            let unloadable = Scene::unloadable(id, name, source_hash, error);
            return Ok(Some((unloadable, None)));
        }
        if entry.switcher_source().is_some() {
            return self
                .derive_switcher_again(id, is_known)
                .map(|scene| scene.map(|scene| (scene, None)));
        }
        let ui_graph = self.to_ui_graph(id)?;
        // What they depend on too - the default functions their unwired inputs may place: a copy
        // of one derived again derives it again.
        let runs: BTreeSet<SceneId> = {
            let on_canvas = (ui_graph.nodes.iter()).flat_map(|node| {
                let nested = (node.nested().values())
                    .flat_map(|nested| nested.placement.placements())
                    .filter_map(|placement| placement.placed.scene());
                node.kind().scene().into_iter().chain(nested)
            });
            let held = (ui_graph.held())
                .flat_map(|held| held.placements())
                .filter_map(|placement| placement.placed.scene());
            self.with_dependencies(on_canvas.chain(held))
        };
        // The rules its UiNodes place too: a changed rule derives it again.
        let places: BTreeSet<SceneId> = (ui_graph.nodes.iter())
            .filter_map(|node| node.kind().rule())
            .collect();
        let hash_of_runs = |hash_of: fn(&Scene) -> u64| {
            session_hash_with(|hasher| {
                for scene in &runs {
                    // A scene landing keeps its hashes: what it was derived from is the same.
                    let derived = (self.entries.scenes.get(*scene).ok())
                        .map(|derived| (hash_of(derived), derived.interface().is_pending()));
                    (scene, derived).hash(hasher);
                }
                for rule in &places {
                    // Reflected again with the scene of its entry, landing later.
                    let reflected = (self.entries.rules.get(rule))
                        .map(|derived| (derived.source_hash(), derived.is_pending()));
                    (rule, reflected).hash(hasher);
                }
            })
        };
        let compile_hash = session_hash_with(|hasher| {
            (&name, entry.authored_spec()).hash(hasher);
            ui_graph.compile_hash().hash(hasher);
            hash_of_runs(Scene::compile_hash).hash(hasher);
        });
        let source_hash = session_hash_with(|hasher| {
            (compile_hash, ui_graph.interface_only_hash()).hash(hasher);
            hash_of_runs(Scene::source_hash).hash(hasher);
        });
        if is_known(source_hash) {
            return Ok(None);
        }
        let hashes = SceneHashes {
            source: source_hash,
            compile: compile_hash,
        };
        let scenes = self.entries.scenes.subset(runs.iter().copied());
        // A scene placing one pending is pending too: its interface waits for theirs, and the
        // UiNodes placing it keep its last one meanwhile.
        let last = self.entries.scenes.latest_interface(id).cloned();
        // What its Inputs' default functions resolve to, which the UiNodes placing it place.
        let copies = ui_graph.owned_entry_copies.clone();
        let (scene, particles) = match &entry.source {
            EntrySource::Graph(_) if scenes.any_pending() => {
                (Scene::pending(id, name, hashes, last), None)
            }
            EntrySource::Graph(_) => {
                let source = GraphScene::new(ui_graph, scenes);
                (Scene::from_source(id, name, hashes, source), None)
            }
            EntrySource::Particles { settings, .. } => {
                let rules = self.entries.particle_rules(places);
                let packs = self.entries.particle_scenes_among(runs);
                let source = Arc::new(ParticleScene::new(
                    ui_graph, *settings, scenes, rules, packs,
                ));
                // Still held while pending: the scenes packing it read its pack pins.
                let scene = match source.interface_state() {
                    InterfaceState::Pending => Scene::pending(id, name, hashes, last),
                    InterfaceState::Ready(_) | InterfaceState::Failed(_) => {
                        Scene::from_shared_source(id, name, hashes, source.clone())
                    }
                };
                (scene, Some(source))
            }
            EntrySource::Switcher(_) | EntrySource::Copy(_) | EntrySource::AuthoredTable(_) => {
                return Err(internal_error!(
                    "deriving scene {id} as a graph, which it is not"
                ));
            }
        };
        Ok(Some((scene.with_owned_entry_copies(copies), particles)))
    }

    /// [`Self::derive_authored_scene_again`] for the Switcher scene `id`, `is_known` telling
    /// whether the `Scene` held is derived from what a source hash covers.
    fn derive_switcher_again(
        &self,
        id: SceneId,
        is_known: impl Fn(u64) -> bool,
    ) -> Result<Option<Scene>> {
        let entry = self
            .scene(id)
            .with_internal_context(|| format!("deriving scene {id}, which is not there"))?;
        let name = entry.name().to_owned();
        let source = (entry.switcher_source()).with_internal_context(|| {
            format!("deriving scene {id} as a Switcher, which it is not")
        })?;
        let runs: BTreeSet<SceneId> = self.with_dependencies(
            (self.placements_in(id)).filter_map(|(_, placement)| placement.placed.scene()),
        );
        let hash_of_runs = |hash_of: fn(&Scene) -> u64| {
            session_hash_with(|hasher| {
                for scene in &runs {
                    let derived = (self.entries.scenes.get(*scene).ok())
                        .map(|derived| (hash_of(derived), derived.interface().is_pending()));
                    (scene, derived).hash(hasher);
                }
            })
        };
        // Read before translating it: what it compiles to, or its interface, changes only with
        // the revision it notes.
        let source_hash = session_hash_with(|hasher| {
            (&name, entry.authored_spec(), source.compiled_at).hash(hasher);
            hash_of_runs(Scene::source_hash).hash(hasher);
        });
        if is_known(source_hash) {
            return Ok(None);
        }
        let switcher = self.to_switcher(id)?;
        let compile_hash = session_hash_with(|hasher| {
            (&name, entry.authored_spec()).hash(hasher);
            switcher.compile_hash().hash(hasher);
            hash_of_runs(Scene::compile_hash).hash(hasher);
        });
        let hashes = SceneHashes {
            source: source_hash,
            compile: compile_hash,
        };
        let scenes = self.entries.scenes.subset(runs.iter().copied());
        let scene = if scenes.any_pending() {
            let last = self.entries.scenes.latest_interface(id).cloned();
            Scene::pending(id, name, hashes, last)
        } else {
            Scene::from_source(id, name, hashes, SwitcherScene::new(switcher, scenes))
        };
        let copies = entry.dependencies().owned_entry_copies.clone();
        Ok(Some(scene.with_owned_entry_copies(copies)))
    }

    /// Why the authored scene `id`, in `cycle` ([`placement_path`] from `id`
    /// back to it), does not load.
    fn cycle_error(&self, id: SceneId, cycle: &[SceneId]) -> Error {
        user_error!(
            "the scene {} places itself{}",
            self.quoted_name(id),
            self.through_clause(cycle)
        )
        .fix("remove one of the nodes placing a scene of the cycle")
    }

    /// Errs, as the user's, when a UiNode of the authored scene `scene` running
    /// `runs` would place `scene` itself, directly or through other graph
    /// scenes: no scene can run inside itself.
    pub(super) fn verify_places_no_cycle(&self, scene: SceneId, runs: &[SceneId]) -> Result<()> {
        self.verify_places_no_cycle_in(&self.placements(), scene, runs)
    }

    /// [`Self::verify_places_no_cycle`] with the project's `placements`.
    pub(super) fn verify_places_no_cycle_in(
        &self,
        placements: &Placements,
        scene: SceneId,
        runs: &[SceneId],
    ) -> Result<()> {
        for &placed in runs {
            if placed == scene {
                return Err(user_error!(
                    "the scene {} cannot place itself",
                    self.quoted_name(scene)
                )
                .fix("place another scene"));
            }
            let Some(path) = placement_path(placements, placed, scene) else {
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
        if through.is_empty() {
            String::new()
        } else {
            format!(", through {}", through.join(", then "))
        }
    }

    /// The name of the scene `id`, quoted: `'Blur'`.
    fn quoted_name(&self, id: SceneId) -> String {
        self.scene(id)
            .map_or_else(|| "?".to_owned(), |scene| format!("'{}'", scene.name()))
    }
}

/// The shortest chain of authored scenes from `from` to `to`, each placing the
/// next, both included - `[id, .., id]` for a cycle through `id`; `None`
/// when `from` places `to` through none.
fn placement_path(placements: &Placements, from: SceneId, to: SceneId) -> Option<Vec<SceneId>> {
    utils::shortest_path(from, to, |scene| {
        placements.get(&scene).cloned().unwrap_or_default()
    })
}

/// Graph scenes: placed in another graph by their Input and Output
/// UiNodes, never in themselves.
#[cfg(test)]
mod tests {
    use crate::document::test_support::*;
    use crate::document::*;
    use compiler::CompileDebugOptions;
    use coollab_formats::ui_graph::{UiNodeIndex, build_preview_graph};
    use coollab_formats::{InputDeclaration, OutputDeclaration};
    use egui::Pos2;
    use egui_noodle::Wire;
    use scene_format::EntryMetadata;
    use shader_utils::NAGA_STACK_SIZE;
    use slots::prelude::{NumberValue, Value};
    use slots::{EditingSpec, SlotId, SlotType, ValueType};
    use tasks::{Config, Tasks};

    fn new_graph(document: &mut Document, name: &str) -> SceneId {
        let id = new_scene_id().unwrap();
        Edit::AddScene {
            id,
            name: name.to_owned(),
            spec: AuthoredSceneSpec::Graph,
            metadata: EntryMetadata::default(),
        }
        .apply(document)
        .unwrap();
        id
    }

    fn add(
        document: &mut Document,
        minter: &mut AuthoredIdMinter,
        scene: SceneId,
        kind: StoredKind,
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

    fn image_input_kind(label: &str) -> StoredKind {
        StoredKind::Input(InputDeclaration {
            id: SlotId::new(label).unwrap(),
            label: label.to_owned(),
            slot_type: SlotType::RADIANCE_IMAGE,
            editing_spec: EditingSpec::default(),
            archetype_part: None,
        })
    }

    fn image_output_kind(label: &str) -> StoredKind {
        StoredKind::Output(OutputDeclaration {
            id: SlotId::new(label).unwrap(),
            label: label.to_owned(),
            slot_type: SlotType::RADIANCE_IMAGE,
            archetype_part: None,
        })
    }

    /// A graph scene taking an image `source`, which it gives on as
    /// `image` through `post.fs`; and its Input UiNode.
    fn post_scene(document: &mut Document, minter: &mut AuthoredIdMinter) -> (SceneId, NodeId) {
        let scene = new_graph(document, "Post scene");
        let source = add(document, minter, scene, image_input_kind("source"));
        let post_fs = scene_kind(document, "post.fs");
        let post = add(document, minter, scene, post_fs);
        let output = add(document, minter, scene, image_output_kind("image"));
        add_wire(
            document,
            Wire {
                from: input_ui_node_pin(source),
                to: input(post, "input_image"),
            },
        );
        add_wire(
            document,
            Wire {
                from: image_output(post),
                to: output_ui_node_pin(output),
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
                .position(|placed| placed.id() == node)
                .unwrap(),
        );
        let (graph, _) = build_preview_graph(&ui_graph, previewed, document.compilable_scenes())?;
        let tasks = Tasks::new(Config {
            worker_stack_size: Some(NAGA_STACK_SIZE),
            ..Config::default()
        })?;
        let compiled = tasks.run_and_wait("compile", |task| async move {
            compiler::compile_root(Box::new(graph), CompileDebugOptions::current(), &task).await
        });
        tasks.shutdown();
        compiled.map(|_| ())
    }

    /// Placed in another graph, a graph scene's UiNode draws its Input
    /// and Output UiNodes as pins, and the graph placing it compiles.
    #[test]
    fn a_graph_scene_placed_in_another_draws_its_inputs_and_outputs() {
        let (mut document, mut minter) = (Document::new(), AuthoredIdMinter::new().unwrap());
        let parent = scene(&mut document);
        let (child, _) = post_scene(&mut document, &mut minter);
        let generator = place(&mut document, &mut minter, "generator.fs");
        let placed = add(
            &mut document,
            &mut minter,
            parent,
            StoredKind::placing_scene(child),
        );
        add_wire(&mut document, wire(generator, placed, "source"));

        let payload = &document.node(placed).unwrap().payload;
        let inputs: Vec<&str> = payload
            .derived()
            .scene_inputs()
            .map(|slot| slot.contract.id.as_str())
            .collect();
        assert_eq!(inputs, ["source"]);
        assert!(
            payload
                .derived()
                .interface()
                .is_some_and(|interface| !interface.outputs.is_empty())
        );
        assert_eq!(document.graph_of(placed).unwrap().wires().len(), 1);
        compile_preview(&document, placed).unwrap();
    }

    /// An input relabelled keeps its id: the wire into it in a graph
    /// placing its scene holds.
    #[test]
    fn a_relabelled_input_keeps_the_wires_into_it() {
        let (mut document, mut minter) = (Document::new(), AuthoredIdMinter::new().unwrap());
        let parent = scene(&mut document);
        let (child, input) = post_scene(&mut document, &mut minter);
        let generator = place(&mut document, &mut minter, "generator.fs");
        let placed = add(
            &mut document,
            &mut minter,
            parent,
            StoredKind::placing_scene(child),
        );
        add_wire(&mut document, wire(generator, placed, "source"));

        let StoredKind::Input(mut declaration) = document
            .node(input)
            .unwrap()
            .payload
            .node
            .kind()
            .to_stored()
        else {
            panic!("the input is an Input UiNode");
        };
        declaration.label = "Picture".to_owned();
        Edit::SetKind {
            id: input,
            kind: StoredKind::Input(declaration),
        }
        .apply(&mut document)
        .unwrap();

        let payload = &document.node(placed).unwrap().payload;
        let labels: Vec<String> = (payload.derived().scene_inputs())
            .map(|slot| slot.label(payload.derived().dimension()).into_owned())
            .collect();
        assert_eq!(labels, ["Picture"]);
        assert_eq!(document.graph_of(placed).unwrap().wires().len(), 1);
    }

    /// No scene runs inside itself: placing it in itself, or in a scene
    /// it places, is refused, naming the scenes.
    #[test]
    fn a_scene_placing_itself_is_refused() {
        let (mut document, mut minter) = (Document::new(), AuthoredIdMinter::new().unwrap());
        let parent = scene(&mut document);
        let (child, _) = post_scene(&mut document, &mut minter);
        let in_itself = Edit::AddNode {
            id: minter.mint(),
            scene: child,
            kind: StoredKind::placing_scene(child),
            pos: Pos2::ZERO,
        }
        .apply(&mut document);
        assert_eq!(in_itself.unwrap_err().kind(), utils::ErrorKind::User);

        add(
            &mut document,
            &mut minter,
            parent,
            StoredKind::placing_scene(child),
        );
        let through_its_child = Edit::AddNode {
            id: minter.mint(),
            scene: child,
            kind: StoredKind::placing_scene(parent),
            pos: Pos2::ZERO,
        }
        .apply(&mut document);
        let error = through_its_child.unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::User);
        let placements = document.placements();
        let refused =
            document.verify_may_place(child, &StoredKind::placing_scene(parent), &placements);
        assert!(refused.is_err());
    }

    /// Two peers each placing one scene in the other merge into a
    /// cycle neither edit could make: neither scene loads, each saying
    /// why.
    #[test]
    fn a_cycle_merged_from_two_peers_does_not_load() {
        let (mut document, mut minter) = (Document::new(), AuthoredIdMinter::new().unwrap());
        let first = scene(&mut document);
        let (second, _) = post_scene(&mut document, &mut minter);
        let mut peer = Document::new();
        peer.import(&[document.export()]).unwrap();

        add(
            &mut document,
            &mut minter,
            first,
            StoredKind::placing_scene(second),
        );
        add(
            &mut peer,
            &mut minter,
            second,
            StoredKind::placing_scene(first),
        );
        document.import(&[peer.export()]).unwrap();

        for id in [first, second] {
            let error = document
                .compilable_scenes()
                .get(id)
                .unwrap()
                .interface()
                .failure()
                .unwrap()
                .clone();
            assert_eq!(error.kind(), utils::ErrorKind::User);
            assert!(document.interface(id).is_none());
        }
    }

    /// Two peers editing two fields of one Input UiNode both keep
    /// theirs: what it is is stored field by field.
    #[test]
    fn two_peers_editing_two_fields_of_a_ui_node_both_keep_theirs() {
        let (mut document, mut minter) = (Document::new(), AuthoredIdMinter::new().unwrap());
        let scene = scene(&mut document);
        let declaration = InputDeclaration {
            id: SlotId::new("speed").unwrap(),
            label: "speed".to_owned(),
            slot_type: SlotType::single(ValueType::Number),
            editing_spec: EditingSpec::default(),
            archetype_part: None,
        };
        let input = add(
            &mut document,
            &mut minter,
            scene,
            StoredKind::Input(declaration.clone()),
        );
        let mut peer = Document::new();
        peer.import(&[document.export()]).unwrap();

        let relabelled = InputDeclaration {
            label: "Speed".to_owned(),
            ..declaration.clone()
        };
        Edit::SetKind {
            id: input,
            kind: StoredKind::Input(relabelled),
        }
        .apply(&mut document)
        .unwrap();
        let ranged = InputDeclaration {
            editing_spec: EditingSpec::of_soft_range(0.0, 2.0),
            ..declaration
        };
        Edit::SetKind {
            id: input,
            kind: StoredKind::Input(ranged),
        }
        .apply(&mut peer)
        .unwrap();
        document.import(&[peer.export()]).unwrap();

        let StoredKind::Input(merged) = document
            .node(input)
            .unwrap()
            .payload
            .node
            .kind()
            .to_stored()
        else {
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
        let (mut document, mut minter) = (Document::new(), AuthoredIdMinter::new().unwrap());
        let parent = scene(&mut document);
        let child = new_graph(&mut document, "Child");
        let speed = add(
            &mut document,
            &mut minter,
            child,
            StoredKind::Input(InputDeclaration {
                id: SlotId::new("speed").unwrap(),
                label: "speed".to_owned(),
                slot_type: SlotType::single(ValueType::Number),
                editing_spec: EditingSpec::default(),
                archetype_part: None,
            }),
        );
        let set_default = |document: &mut Document, value: f64| {
            Edit::SetSlotValue {
                id: speed.into(),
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
            StoredKind::placing_scene(child),
        );
        let value_on_placed = |document: &Document| {
            document
                .node(placed)
                .unwrap()
                .payload
                .node
                .slot_value(input_id("speed"))
                .cloned()
        };
        assert_eq!(value_on_placed(&document), Some(number(2.0)));

        set_default(&mut document, 5.0);
        assert_eq!(value_on_placed(&document), Some(number(2.0)));
    }
}
