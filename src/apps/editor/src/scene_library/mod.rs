//! Loading the scenes we ship, and keeping the library in step with
//! the files on disk.

mod watch;

pub use watch::{StartWatchingLibraryFiles, keep_watching_library_files};

use coollab_scenes::{CopySource, ImportIndex, LibraryModules, MODULES_FOLDER};
use coollab_scenes::{LibraryFileChange, SceneLibrary, VersionsBefore, read_file_changes};
use scene_format::{FileFormat, FileOnDisk, SIDECAR_EXTENSION};
use slots::Package;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use utils::{Error, OptionExt, Result, foldwatch};
use utils::{ResultExt, internal_error};

/// Where the library we ship lives (`214-Scene Formats.md`: a folder of entries of every format,
/// filed by what they work on - `Images/`, `Shapes/`, `Particles/`, ... - for developers to
/// browse, since nothing reads the entries' folders; `Modules/`'s layout names its modules). A
/// debug build reads them from the sources, so editing one shows up live. A release build looks where the packages
/// put them first, then in the sources, for a release build run from its `target/` folder. See
/// `201-Cross-Platform Release Builds.md`.
pub fn shipped_library_folder() -> Result<PathBuf> {
    let in_sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("res/Library");
    if cfg!(debug_assertions) {
        return Ok(in_sources);
    }
    let packaged = packaged_resources_folder()?.join("Library");
    if packaged.is_dir() {
        return Ok(packaged);
    }
    if in_sources.is_dir() {
        return Ok(in_sources);
    }
    // Only the packaged path: the sources one is the build machine's, meaningless to a user.
    Err(
        internal_error!("the library files are missing from {}", packaged.display())
            .fix("reinstall Coollab"),
    )
}

/// Where each package puts `res/`, relative to the executable: inside the
/// `.app` bundle on macOS, in `share/coollab` of the install prefix on Linux
/// (the Flatpak's `/app` and the tarball alike), next to it on Windows.
fn packaged_resources_folder() -> Result<PathBuf> {
    let executable = std::env::current_exe().context("could not locate the Coollab executable")?;
    let executable_folder = executable
        .parent()
        .with_context(|| format!("{} has no parent folder", executable.display()))?;
    Ok(if cfg!(target_os = "macos") {
        executable_folder.join("../Resources/res")
    } else if cfg!(target_os = "windows") {
        executable_folder.join("res")
    } else {
        executable_folder.join("../share/coollab/res")
    })
}

/// Watches the libraries' folders for their files, and the sidecars beside
/// them. Creates the user's folder, with its folder of modules, `Modules/`, when they are
/// missing, so they can find where to put theirs; never the shipped one, which we never write to.
/// Its first batch of events is every file there, so taking it loads the
/// whole library. Walks every folder: off the UI thread.
pub fn watch_library_folders(roots: &BTreeMap<Package, PathBuf>) -> Result<foldwatch::Watcher> {
    if let Some(root) = roots.get(&Package::User) {
        utils::create_folder(&root.join(MODULES_FOLDER))
            .context("could not create the library folder")
            .fix("check where it goes is writable")?;
    }
    let mut extensions = CopySource::<FileOnDisk>::extensions();
    extensions.extend(
        CopySource::<FileOnDisk>::reads()
            .into_iter()
            .map(|(extension, _)| extension),
    );
    extensions.push(SIDECAR_EXTENSION);
    extensions.sort_unstable();
    extensions.dedup();
    foldwatch::Watcher::new(roots.values().map(PathBuf::as_path), extensions)
        .context("could not watch the library files")
        .fix("check the library folders exist and are readable")
}

/// The shipped library, loaded at once: what the editor loads in a task.
#[cfg(test)]
fn load_scene_library() -> SceneLibrary {
    let library_root = shipped_library_folder().unwrap();
    let roots = BTreeMap::from([(Package::Coollab, library_root.clone())]);
    let watcher = watch_library_folders(&roots).unwrap();
    let mut scene_library = SceneLibrary::new(&library_root).unwrap();
    let (changes, watch_failure) = read_library_file_changes(
        &watcher,
        &roots,
        scene_library.modules(),
        scene_library.import_index(),
    );
    assert!(watch_failure.is_none(), "{watch_failure:?}");
    // A shipped file that does not read would otherwise drop out of every test going through
    // the listed entries.
    let failures: Vec<String> = (changes.iter())
        .filter_map(|change| Some(format!("{}", change.problem()?)))
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    apply_library_file_changes(&mut scene_library, changes);
    scene_library.finish_loading();
    // Nor two entries sharing an id, which the library refuses both of.
    scene_library.verify_ids().unwrap();
    scene_library
}

/// Drains the watcher's pending events, reading and parsing each file - the
/// slow half of a reload, which needs only `modules` and `imports`, the
/// library's ([`SceneLibrary::modules`], [`SceneLibrary::import_index`]), and
/// so runs off the UI thread (`coollab_scenes::read_file_changes`). Also what
/// kept the folder from being watched since the last drain, if anything did.
pub fn read_library_file_changes(
    watcher: &foldwatch::Watcher,
    roots: &BTreeMap<Package, PathBuf>,
    modules: &Arc<LibraryModules>,
    imports: &ImportIndex,
) -> (Vec<LibraryFileChange>, Option<Error>) {
    let (events, watch_errors) = watcher.take_events();
    let watch_failure =
        Error::merged("some library files could not be watched", watch_errors).map(|error| {
            error.fix(
                "check the library folder is readable: changes to those files are not picked up",
            )
        });
    (
        read_file_changes(events, roots, modules, imports),
        watch_failure,
    )
}

/// Applies `changes` to the library in one batch, and answers the versions it moved, as they
/// were just before ([`SceneLibrary::apply`]): none when a file whose content the library
/// already has (a save that changed nothing) is all it held.
pub fn apply_library_file_changes(
    scene_library: &mut SceneLibrary,
    changes: Vec<LibraryFileChange>,
) -> VersionsBefore {
    // One batch: the versions are worked out once, not once per file. A
    // sidecar that does not parse is reported by the caller.
    scene_library.apply(
        changes
            .into_iter()
            .filter_map(LibraryFileChange::into_library_change),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::NodeId;
    use crate::document::{Document, NewVersion, SceneId};
    use compiler::BoundSlots;
    use compiler::hir_graph::HirGraph;
    use compiler::ir::UpdateRate;
    use compiler::ir::{HirConstantDyn, HirEmbeddedFile, HirParseCsv};
    use compiler::particles::ParticleShape;
    use compiler::particles::{
        AttributeKey, Dimension, HirParticleSystem, MinRateFrom, ParticlePopulation, ParticleRule,
        ParticleRuleInstance, ParticleSources, Population, RuleInputKind, RuleInstance,
        SystemSource, plan_particle_system,
    };
    use compiler::pin::PinType;
    use compiler::{CompileDebugOptions, NotShownAsAnImage};
    use coollab_formats::ui_graph::{
        UiGraph, UiNode, UiNodeIndex, build_preview_graph, place_owned_defaults,
    };
    use coollab_formats::{Audience, RuleReflection, StoredKind, has_no_function_unwired};
    use coollab_scenes::{
        Category, CopySource, EntryLocation, Group, GroupBox, LibraryEntry, SceneCopySource,
        SpotPlace, group_of,
    };
    use runtime::{AuthoredId, UiNodePath, ValueStore};
    use slots::LibraryEntryId;
    use slots::prelude::Value;
    use slots::{
        ArchetypePart, Arriving, ElementRole, GenericBound, GenericName, LeafType, Member,
        SimulationRole, SlotId, SlotType, Table, ValueType, default_code_encoding,
    };
    use std::collections::{BTreeSet, HashSet};
    use std::sync::Arc;
    use strum::IntoEnumIterator;
    use utils::OptionExt;

    const GENERATOR: &str = r#"/*
{ "DESCRIPTION": "generator", "CATEGORIES": [], "INPUTS": [] }
*/
void main() { gl_FragColor = vec4(1.0); }
"#;

    /// A file nested in folders of the user's own is an entry, and the
    /// sidecar beside it, watched like it, gives it metadata.
    #[test]
    fn a_nested_file_and_its_sidecar_are_loaded() {
        let shipped = tempfile::tempdir().unwrap();
        let folder = shipped.path().join("Mine").join("Soft ones");
        utils::create_folder(&folder).unwrap();
        std::fs::write(folder.join("soft.fs"), GENERATOR).unwrap();
        std::fs::write(folder.join("soft.fs.clbmeta"), "{ keywords: ['smooth'] }").unwrap();
        let roots = BTreeMap::from([(Package::Coollab, shipped.path().to_owned())]);
        let watcher = watch_library_folders(&roots).unwrap();
        let mut scene_library = SceneLibrary::new(shipped.path()).unwrap();
        let (changes, failure) = read_library_file_changes(
            &watcher,
            &roots,
            scene_library.modules(),
            scene_library.import_index(),
        );
        assert!(failure.is_none(), "{failure:?}");
        assert!((changes.iter()).any(|change| matches!(change, LibraryFileChange::Sidecar { .. })));
        apply_library_file_changes(&mut scene_library, changes);
        let location = EntryLocation::File {
            package: Package::Coollab,
            path: "Mine/Soft ones/soft.fs".to_owned(),
        };
        assert!(
            scene_library
                .entry_at(&location)
                .unwrap()
                .metadata()
                .keywords
                .iter()
                .eq(["smooth"])
        );
    }

    #[test]
    fn watching_makes_the_users_library_folder_but_never_the_shipped_one() {
        let parent = tempfile::tempdir().unwrap();
        let shipped = parent.path().join("shipped");
        let user = parent.path().join("user");
        let roots = BTreeMap::from([
            (Package::Coollab, shipped.clone()),
            (Package::User, user.clone()),
        ]);
        // Fails to watch the missing shipped folder: only what it made matters.
        let _ = watch_library_folders(&roots);
        assert!(user.join("Modules").is_dir());
        assert!(!shipped.exists());
    }

    /// The user's library is read next to ours: its own scenes are listed, and
    /// one of the id of a shipped one beside it, in its own package - nothing
    /// shadows anything.
    #[test]
    fn the_users_library_is_read_next_to_the_shipped_one() {
        let shipped = tempfile::tempdir().unwrap();
        let user = tempfile::tempdir().unwrap();
        let user_root = user.path().join("Library");
        for (root, name) in [
            (shipped.path(), "shared.fs"),
            (shipped.path(), "shipped.fs"),
            (user_root.as_path(), "shared.fs"),
            (user_root.as_path(), "mine.fs"),
        ] {
            utils::create_folder(root).unwrap();
            std::fs::write(root.join(name), GENERATOR).unwrap();
        }
        let roots = BTreeMap::from([
            (Package::Coollab, shipped.path().to_owned()),
            (Package::User, user_root.clone()),
        ]);
        let watcher = watch_library_folders(&roots).unwrap();
        let mut scene_library = SceneLibrary::new(shipped.path())
            .unwrap()
            .with_user_root(&user_root);
        let (changes, failure) = read_library_file_changes(
            &watcher,
            &roots,
            scene_library.modules(),
            scene_library.import_index(),
        );
        assert!(failure.is_none(), "{failure:?}");
        apply_library_file_changes(&mut scene_library, changes);

        let listed: Vec<String> = (scene_library.listed_entries())
            .filter(|entry| matches!(entry.location(), EntryLocation::File { .. }))
            .map(|entry| entry.id().to_string())
            .collect();
        assert_eq!(
            listed,
            [
                "coollab::shared",
                "coollab::shipped",
                "user::mine",
                "user::shared",
            ]
        );
    }

    /// Every entry of `library` placed in a fresh project, the way a command
    /// places it: a project runs its own copies, never the library's files
    /// (`211-Scenes and Library Copies.md`), with the default functions their
    /// unwired inputs place. Each entry's copy in the project, with the
    /// project to compile against.
    fn placed_in_a_project(library: &SceneLibrary) -> (Document, Vec<(LibraryEntryId, SceneId)>) {
        let mut document = Document::new();
        let mut placed = Vec::new();
        // A module is imported, never placed.
        for entry in (library.listed_entries()).filter(|entry| !entry.source().is_module()) {
            let version = NewVersion::of_entry(entry);
            let (id, edits) = document
                .add_edits(entry.display_name(), version, library)
                .unwrap();
            for edit in edits {
                edit.apply(&mut document).unwrap();
            }
            placed.push((entry.id().clone(), id));
        }
        document.land_wanted_on_this_thread().unwrap();
        (document, placed)
    }

    /// Every scene we ship must survive the whole path the editor puts it
    /// through when it is placed on the canvas. It ends at the executable and
    /// the store its defaults seed, so this needs no GPU. A shader that only
    /// breaks on the GPU is not covered - the snapshot suite is what does that.
    /// Not the built-in scenes only tests place, which do not ship
    /// (`Audience::Tests`): a stand-in among them does not compile. Nor the
    /// modules, which nothing places. A Brick playing simulation roles is
    /// placed as a scene, as a node graph places it - unless a graph wires
    /// none of its outputs: its own test compiles it in a particle scene.
    /// What the preview cannot show yet, a function of a value no image
    /// shows (a vector field), is not compiled; a function of one number is,
    /// as its plot or its ramp.
    #[test]
    fn every_shipped_node_compiles_and_is_seeded_when_placed_alone() {
        let scene_library = load_scene_library();
        let skipped: Vec<LibraryEntryId> = (scene_library.listed_entries())
            .filter(|entry| match entry.source() {
                CopySource::Scene(SceneCopySource::BuiltIn(_)) => is_for_tests_only(entry),
                CopySource::Scene(SceneCopySource::Brick(_)) => {
                    !entry.to_place().unwrap().can_be_placed_as_scene()
                }
                CopySource::Module(_) => true,
                CopySource::Scene(
                    SceneCopySource::Isf(_)
                    | SceneCopySource::Image(_)
                    | SceneCopySource::Video(_)
                    | SceneCopySource::Table(_),
                ) => false,
            })
            .map(|entry| entry.id().clone())
            .collect();
        let (document, placed) = placed_in_a_project(&scene_library);
        assert!(
            !placed.is_empty(),
            "no nodes found under {}",
            scene_library.root(Package::Coollab).unwrap().display()
        );

        let scenes = document.compilable_scenes().clone();
        let failures: Vec<String> = compile_tasks()
            .run_and_wait("compile every shipped node", |task| async move {
                let mut failures = Vec::new();
                for (entry, scene) in placed {
                    if skipped.contains(&entry) {
                        continue;
                    }
                    // Only what is wired into it binds a generic scene, and
                    // only a pick an input calling one on each row: the built-in ones' own
                    // tests place them on a Table, their functions picked. Nor does a function
                    // input with no default compile unwired: their own tests wire one.
                    if scenes.interface(scene).is_some_and(|interface| {
                        interface.is_generic()
                            || interface.inputs_called_on_rows().next().is_some()
                            || (interface.inputs.iter())
                                .any(|input| has_no_function_unwired(input, Dimension::default()))
                    }) {
                        continue;
                    }
                    let mut ui_graph = UiGraph::new(
                        // The graph placing it: any does.
                        SceneId::from_raw(0),
                        vec![UiNode::new(
                            NodeId::new(0, 0),
                            entry.to_string(),
                            StoredKind::placing_scene(scene),
                        )],
                        vec![],
                    );
                    // As the document holds it: its defaults placed into its inputs.
                    let built = place_owned_defaults(&mut ui_graph, &scenes, None)
                        .and_then(|_| build_preview_graph(&ui_graph, UiNodeIndex(0), &scenes));
                    let compiled = match built {
                        Ok((graph, _)) => {
                            compiler::compile_root(
                                Box::new(graph),
                                CompileDebugOptions::current(),
                                &task,
                            )
                            .await
                        }
                        Err(error) => Err(error),
                    };
                    match compiled {
                        // The preview showing no function of a value no image shows yet (a
                        // vector field, a position), nor a 3D shape, for which `Rendered::of`
                        // holds a `TODO(Editor)`.
                        Err(error) if error.find::<NotShownAsAnImage>().is_some() => {}
                        Err(error) => failures.push(format!("{entry}: {error}")),
                        // Seeded with its defaults, as instantiating it is: a default its
                        // input does not hold fails there, not at compile.
                        Ok(compiled) => {
                            if let Err(error) = ValueStore::seeded(&compiled.executable) {
                                failures.push(format!("{entry}: {error}"));
                            }
                        }
                    }
                }
                Ok(failures)
            })
            .unwrap();

        assert!(
            failures.is_empty(),
            "{} node(s) failed to compile or to seed their defaults:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }

    /// Every group's default implementation ships and implements the group: the entry a Blend
    /// node and a Switcher's layer place before another is picked.
    #[test]
    fn every_group_s_default_implementation_ships_in_the_group() {
        let scene_library = load_scene_library();
        for group in Group::iter() {
            let entry = scene_library.find(&group.default_implementation()).unwrap();
            assert_eq!(group_of(entry.interface()), Some(group));
        }
    }

    /// Every category a shipped entry declares is one of the menu's, which orders their boxes - a
    /// misspelt or forgotten one would sit apart, after them - and shows as a box: none in a tab
    /// laid out as one grid, where it would be dead data.
    #[test]
    fn every_shipped_category_is_one_of_the_menu_s() {
        let scene_library = load_scene_library();
        let mut wrong = Vec::new();
        // A built-in for tests only is never listed in a user's menu.
        for entry in (scene_library.listed_entries()).filter(|entry| !is_for_tests_only(entry)) {
            let categories = &entry.metadata().categories;
            for category in categories {
                if !Category::new(category.clone()).is_the_menu_s() {
                    wrong.push(format!("{}: {category}", entry.display_name()));
                }
            }
            let shows_a_box = (entry.spots().iter())
                .any(|spot| matches!(spot.place, SpotPlace::GroupBox(GroupBox::Category(_))));
            if !categories.is_empty() && !shows_a_box {
                wrong.push(format!("{}: in no tab of boxes", entry.display_name()));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// No shipped entry has a keyword its name already contains, which the search finds through
    /// the name alone (`guidelines/library.md`).
    #[test]
    fn no_shipped_keyword_is_in_its_name() {
        let scene_library = load_scene_library();
        let mut repeated = Vec::new();
        for entry in scene_library.listed_entries() {
            for keyword in &entry.metadata().keywords {
                // The search's own question: a keyword scoring as the name does adds nothing.
                if utils::similarity(keyword, entry.display_name()) >= 1.0 {
                    repeated.push(format!("{}: {keyword}", entry.display_name()));
                }
            }
        }
        assert!(repeated.is_empty(), "{}", repeated.join("\n"));
    }

    /// No shipped Brick declares a slot's label it would read without declaring one: its id as
    /// words, or what its role names it (`guidelines/library.md`). An ISF's `LABEL`s stay, for
    /// the other hosts that do not derive them.
    #[test]
    fn no_shipped_label_repeats_its_default() {
        let scene_library = load_scene_library();
        let mut repeated = BTreeSet::new();
        let bricks = (scene_library.listed_entries())
            .filter(|entry| matches!(entry.source(), CopySource::Scene(SceneCopySource::Brick(_))));
        for entry in bricks {
            let interface = entry.interface();
            for dimension in [Dimension::Two, Dimension::Three] {
                for input in &interface.inputs {
                    let undeclared = input.clone().with_label(None, None);
                    if input.fields(dimension).label.is_some()
                        && undeclared.pin_label(dimension) == input.pin_label(dimension)
                        && undeclared.label(dimension) == input.label(dimension)
                    {
                        repeated.insert(format!("{}: {}", entry.display_name(), input.contract.id));
                    }
                }
                for output in &interface.outputs {
                    let undeclared = output.clone().with_label(None, None);
                    if output.fields(dimension).label.is_some()
                        && undeclared.pin_label(dimension) == output.pin_label(dimension)
                        && undeclared.label(dimension) == output.label(dimension)
                    {
                        repeated.insert(format!(
                            "{}: {}",
                            entry.display_name(),
                            output.contract.id
                        ));
                    }
                }
            }
        }
        assert!(
            repeated.is_empty(),
            "{}",
            repeated.into_iter().collect::<Vec<_>>().join("\n")
        );
    }

    /// Every shipped blend of colours plays `blend.opacity`, which a Switcher's layer shows as its
    /// opacity.
    #[test]
    fn every_shipped_blend_of_colours_plays_an_opacity() {
        let scene_library = load_scene_library();
        let mut missing = Vec::new();
        for entry in scene_library.listed_entries() {
            let interface = entry.interface();
            let blends_colours =
                (interface.input_playing(ArchetypePart::BlendOver)).is_some_and(|over| {
                    (over.contract.slot_type().as_leaf())
                        .is_some_and(|over| over.value_type().is_color())
                });
            if blends_colours
                && interface
                    .input_playing(ArchetypePart::BlendOpacity)
                    .is_none()
            {
                missing.push(entry.display_name().to_owned());
            }
        }
        assert!(missing.is_empty(), "{}", missing.join("\n"));
    }

    fn is_for_tests_only(entry: &LibraryEntry) -> bool {
        match entry.source() {
            CopySource::Scene(SceneCopySource::BuiltIn(source)) => {
                source.scene().unwrap().audience == Audience::Tests
            }
            _ => false,
        }
    }

    /// Every rule of the `Particles` tab is filed under the kind of its first stage, works in
    /// both dimensions, plans in a 3D system, no extent of its 3D defaults flat - a 2D `size`
    /// would give a 3D box no depth, killing or flattening everything - and compiles in a 2D
    /// system of its own: a pool of its own when it spawns, beside Spawn at Rate when it kills - a
    /// population refuses a kill - a population's rule otherwise.
    // TODO(Particles) a system in 3D too, once a pass binds a 3D vector (the renderer overhaul).
    #[test]
    fn every_shipped_particle_rule_compiles_in_both_dimensions() {
        let scene_library = load_scene_library();
        // Beside the renderers, built in.
        let rules: Vec<&LibraryEntry> = (scene_library.listed_entries())
            .filter(|entry| entry.rule().is_some())
            .collect();
        assert!(
            !rules.is_empty(),
            "no particle rules found under {}",
            scene_library.root(Package::Coollab).unwrap().display()
        );
        let rule_of = |entry: &LibraryEntry| match &entry.rule().unwrap().reflection {
            RuleReflection::Done(Ok(rule)) => rule.clone(),
            other => panic!("a library's rule is reflected as it is read: {other:?}"),
        };
        for entry in &rules {
            let name = entry.display_name();
            let rule = rule_of(entry);
            let reflected = (rule.reflected_in(Dimension::Three))
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            let source = SystemSource {
                dimension: Dimension::Three,
                shape: ParticleShape::Disk,
                rules: vec![RuleInstance {
                    id: UiNodePath::of_ui_node(AuthoredId::new(0, 1)),
                    declaration: &rule.declaration,
                    reflected,
                    undriven: HashSet::new(),
                    lifted_inputs: HashSet::new(),
                    filter: Default::default(),
                }],
                // A pool of its own when it spawns, a population otherwise.
                populations: (!rule.declaration.is_spawner())
                    .then(|| Population {
                        id: UiNodePath::of_ui_node(AuthoredId::new(0, 0)),
                        seeded: vec![AttributeKey::Role(ElementRole::Position)],
                    })
                    .into_iter()
                    .collect(),
                table_spawners: Vec::new(),
                external_reads: Vec::new(),
                functions: Vec::new(),
            };
            // A population refuses a kill.
            if !rule.declaration.plays(SimulationRole::Kill) {
                plan_particle_system(&source).unwrap_or_else(|error| panic!("{name}: {error}"));
            }
            for input in reflected.inputs() {
                let is_extent = input.contract.id.as_str().ends_with("size");
                if let (true, Some(default)) = (is_extent, &input.fields(Dimension::Two).default)
                    && let Some(components) = default.float_components()
                {
                    assert!(
                        components.iter().all(|component| *component != 0.0),
                        "{name}: the 3D default of `{}` is flat",
                        input.contract.id
                    );
                }
            }
        }
        let spawn_at_rate = (rules.iter())
            .find(|entry| entry.display_name() == "Spawn at Rate")
            .map(|entry| rule_of(entry))
            .unwrap();
        let systems: Vec<(String, Vec<Arc<ParticleRule>>)> = (rules.iter())
            .map(|entry| {
                let rule = rule_of(entry);
                let mut system_rules = vec![rule.clone()];
                if rule.declaration.plays(SimulationRole::Kill) {
                    system_rules.push(spawn_at_rate.clone());
                }
                (entry.id().to_string(), system_rules)
            })
            .collect();

        let failures: Vec<String> = compile_tasks()
            .run_and_wait("compile every shipped particle rule", |task| async move {
                let mut failures = Vec::new();
                for (name, system_rules) in systems {
                    let compiled = match system_alone(system_rules) {
                        Ok(graph) => compiler::compile_unit(
                            Box::new(graph),
                            CompileDebugOptions::current(),
                            &task,
                        )
                        .await
                        .map(|_| ()),
                        Err(error) => Err(error),
                    };
                    if let Err(error) = compiled {
                        failures.push(format!("{name}: {error}"));
                    }
                }
                Ok(failures)
            })
            .unwrap();
        assert!(
            failures.is_empty(),
            "{} rule(s) failed to compile:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }

    /// Every shipped Brick generic over a parameter builds bound to each ValueType its bound
    /// admits, each of its inputs at its default - a number written for a `T` read in the vector
    /// `T` is bound to (Multiply's `b: 1`) - and compiles where the preview shows what it outputs:
    /// placed alone, it shows no vector. Bound as a placement binds it, by what arrives into the
    /// inputs naming the parameter; one only a Table names is not bound here.
    #[test]
    fn every_shipped_generic_brick_builds_at_each_type_its_bound_admits() {
        let scene_library = load_scene_library();
        let (document, placed) = placed_in_a_project(&scene_library);
        let scenes = document.compilable_scenes().clone();
        let bricks: BTreeSet<LibraryEntryId> = (scene_library.listed_entries())
            .filter(|entry| matches!(entry.source(), CopySource::Scene(SceneCopySource::Brick(_))))
            .map(|entry| entry.id().clone())
            .collect();
        // Each placement: the Brick, the parameter bound, and the ValueType it is bound to.
        let mut placements = Vec::new();
        for (entry, scene) in placed {
            let Some(interface) = (bricks.contains(&entry))
                .then(|| scenes.interface(scene))
                .flatten()
            else {
                continue;
            };
            let generics: BTreeMap<GenericName, GenericBound> = (interface.inputs.iter())
                .filter_map(|input| input.contract.parameter())
                .map(|generic| (generic.name.clone(), generic.bound))
                .collect();
            for (name, bound) in generics {
                for value_type in ValueType::iter().filter(|value_type| bound.admits(*value_type)) {
                    placements.push((entry.clone(), scene, name.clone(), value_type));
                }
            }
        }
        assert!(!placements.is_empty(), "no generic Brick is shipped");

        let failures: Vec<String> = compile_tasks()
            .run_and_wait("build every shipped generic Brick", |task| async move {
                let mut failures = Vec::new();
                for (entry, scene, name, value_type) in placements {
                    let compiled = async {
                        let scene = scenes.get(scene)?;
                        let interface = scene.interface().ready_or_error()?;
                        let mut leaf = LeafType::single(value_type);
                        if value_type.is_color() {
                            leaf = leaf.with_alpha();
                        }
                        let encoding = default_code_encoding(value_type)?;
                        let types = interface.bind(None, |slot| {
                            let contract = &interface.input(slot.as_str())?.contract;
                            let names_it = contract.parameter()?.name == name
                                && contract.slot_type().named_table().is_none();
                            names_it.then(|| Arriving {
                                slot_type: SlotType::Leaf(leaf.clone()),
                                encoding: Some(encoding.into()),
                                conversion: None,
                            })
                        })?;
                        let bound = BoundSlots {
                            types,
                            ..BoundSlots::default()
                        };
                        let callee = scene.callee_for(&bound);
                        callee.start_build(&task).await?;
                        callee
                            .built()
                            .internal_context("a callee is built once its build is awaited")??;
                        let (call, _) =
                            scene.place(entry.to_string(), &bound, UpdateRate::EveryFrame)?;
                        let options = CompileDebugOptions::current();
                        match compiler::compile_root(Box::new(call), options, &task).await {
                            Err(error) if error.find::<NotShownAsAnImage>().is_some() => Ok(()),
                            compiled => compiled.map(|_| ()),
                        }
                    };
                    if let Err(error) = compiled.await {
                        failures.push(format!("{entry} with `{name}` a {value_type:?}: {error}"));
                    }
                }
                Ok(failures)
            })
            .unwrap();
        assert!(
            failures.is_empty(),
            "{} placement(s) failed:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }

    /// A 2D system of `rules`, each value input at its default, each image black, its particle
    /// Table out: a pool when one of them spawns, a population of two particles otherwise.
    fn system_alone(rules: Vec<Arc<ParticleRule>>) -> utils::Result<HirGraph> {
        let mut graph = HirGraph::new();
        let spawns = (rules.iter()).any(|rule| rule.declaration.is_spawner());
        let instances: Vec<ParticleRuleInstance> = (rules.into_iter().zip(1..))
            .map(|(rule, counter)| {
                let id = UiNodePath::of_ui_node(AuthoredId::new(0, counter));
                ParticleRuleInstance::new(id, rule, Dimension::Two)
            })
            .collect::<utils::Result<_>>()?;
        let table = Table::new(
            vec![Member::deducing_role(
                SlotId::new("position")?,
                SlotType::column_of(ValueType::Vector2),
            )],
            Vec::new(),
        )?;
        let population = (!spawns).then(|| ParticlePopulation {
            id: UiNodePath::of_ui_node(AuthoredId::new(0, 0)),
            table: table.clone(),
        });
        let sources = ParticleSources {
            rules: instances.clone(),
            populations: population.into_iter().collect(),
            ..ParticleSources::default()
        };
        let mut system = HirParticleSystem::new(Dimension::Two, sources, MinRateFrom::Rules)?;
        if !spawns {
            let mut parse = HirParseCsv::new(table)?;
            parse
                .bytes
                .connect(graph.add_node(HirEmbeddedFile::new(Arc::new(
                    b"position_x,position_y\n0,0\n0.5,0.5\n".to_vec(),
                ))));
            system.population()?.connect(graph.add_node(parse))?;
        }
        for instance in &instances {
            let inputs = instance.reflected.inputs();
            for input in inputs.iter().filter(|input| !input.contract.compile_time) {
                let pin = system.rule_input(&instance.id, &input.contract.id)?;
                // A function input takes a constant function of its type's default value.
                let value = match (RuleInputKind::of(input), pin.pin_type()) {
                    (RuleInputKind::Function, PinType::ValueFunction(function)) => {
                        Value::default_of_value_type(function.encoding.value_type()).unwrap()
                    }
                    _ => input.fields(Dimension::Two).default.clone().unwrap(),
                };
                pin.connect(graph.add_node(HirConstantDyn::new(value)))?;
            }
        }
        let particles = graph.add_node(system).output_pin_named("particles")?;
        graph.set_output(particles);
        Ok(graph)
    }

    /// Workers with the stack naga needs, as the app has.
    fn compile_tasks() -> tasks::Tasks {
        tasks::Tasks::new(tasks::Config {
            worker_stack_size: Some(shader_utils::NAGA_STACK_SIZE),
            ..tasks::Config::default()
        })
        .unwrap()
    }
}
