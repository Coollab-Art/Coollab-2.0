use super::*;
use compiler::particles::Dimension;
use compiler::{CompileDebugOptions, GenericBindings, ModuleResolver, SharedModuleResolver};

use runtime::operations::prelude::DataType;
use scene_format::{EntryMetadata, read_sidecar_of};
use slots::EntryId;
use std::collections::BTreeSet;

const GENERATOR_ISF: &str = r#"/*
{
  "DESCRIPTION": "test",
  "CATEGORIES": [],
  "INPUTS": []
}
*/
void main() { gl_FragColor = vec4(1.0); }
"#;

/// Declares an audio input, which its scene reads through the inherited `audio` role, and an
/// image one.
const POST_PROCESS_ISF: &str = r#"/*
{
  "DESCRIPTION": "modifier",
  "CATEGORIES": [],
  "INPUTS": [
    { "NAME": "sound", "TYPE": "audio" },
    { "NAME": "inputImage", "TYPE": "image" }
  ]
}
*/
void main() { gl_FragColor = vec4(0.0); }
"#;

/// The file at `path` in the shipped library.
fn shipped(path: &str) -> EntryLocation {
    EntryLocation::File {
        package: Package::Coollab,
        path: path.into(),
    }
}

/// The file at `path` in the user's library.
fn user(path: &str) -> EntryLocation {
    EntryLocation::File {
        package: Package::User,
        path: path.into(),
    }
}

fn id(reference: &str) -> LibraryEntryId {
    reference.parse().unwrap()
}

fn library() -> SceneLibrary {
    SceneLibrary::new("nodes").unwrap()
}

/// A Brick computing a number.
const NUMBER_BRICK: &str = r#"
```json5
{outputs: [{id: "main", type: {value_type: "Number"}, role: "generator.output"}]}
```

```wgsl
fn main() -> f32 { return 1.0; }
```
"#;

fn add_brick_text(lib: &mut SceneLibrary, location: &EntryLocation, text: &str) {
    let (entry, _) = LibraryEntry::of_brick(location, text, &SharedModuleResolver::none()).unwrap();
    lib.add_or_replace_entry(entry);
}

/// Two entries of one id in one package are both refused, whatever their formats and
/// folders, a built-in scene included, until one of them goes.
#[test]
fn two_entries_of_one_id_are_refused_both() {
    let mut lib = library();
    add_brick_text(&mut lib, &shipped("Bricks/Disk.clbbrick"), NUMBER_BRICK);
    assert!(lib.find(&id("coollab::Disk")).is_some());
    assert!(lib.verify_ids().is_ok());
    lib.add_or_replace_isf(&shipped("ISF/Disk.fs"), GENERATOR_ISF.into())
        .unwrap();
    assert!(lib.find(&id("coollab::Disk")).is_none());
    assert!(lib.verify_ids().is_err());
    assert!(
        lib.listed_entries()
            .all(|entry| entry.id() != &id("coollab::Disk"))
    );
    lib.remove_entry(&shipped("ISF/Disk.fs"));
    assert!(lib.find(&id("coollab::Disk")).is_some());
    assert!(lib.verify_ids().is_ok());

    let sort = id("coollab::table.sort");
    assert!(lib.find(&sort).is_some());
    add_brick_text(
        &mut lib,
        &shipped("Bricks/Sort.clbbrick"),
        &NUMBER_BRICK.replace("{outputs", "{id: 'table.sort', outputs"),
    );
    assert!(
        lib.find(&sort).is_none(),
        "a built-in scene's id is refused too"
    );
    assert!(lib.verify_ids().is_err());
}

/// An entry declaring its id is found by it wherever its file is, renamed or moved: an id
/// declared by its file or by its sidecar.
#[test]
fn an_entry_is_found_by_its_declared_id_after_its_file_moves() {
    let mut lib = library();
    let brick = NUMBER_BRICK.replace("{outputs", "{id: 'Round', outputs");
    add_brick_text(&mut lib, &shipped("Bricks/Disk.clbbrick"), &brick);
    assert!(lib.find(&id("coollab::Disk")).is_none());
    let version = lib.find(&id("coollab::Round")).unwrap().version_hash();
    lib.remove_entry(&shipped("Bricks/Disk.clbbrick"));
    add_brick_text(&mut lib, &shipped("Shapes/Circle.clbbrick"), &brick);
    assert_eq!(
        lib.find(&id("coollab::Round")).unwrap().version_hash(),
        version
    );

    let isf = shipped("ISF/soft.fs");
    lib.add_or_replace_isf(&isf, GENERATOR_ISF.into()).unwrap();
    assert!(lib.find(&id("coollab::soft")).is_some());
    let sidecar = EntryDeclaration {
        id: Some(EntryId::new("Soft Blur").unwrap()),
        ..EntryDeclaration::default()
    };
    lib.set_sidecar(&isf, Some(sidecar));
    assert!(lib.find(&id("coollab::soft")).is_none());
    assert_eq!(
        lib.find(&id("coollab::Soft Blur")).unwrap().location(),
        &isf
    );
}

/// An entry is identified by the id it declares, else by its file's name without the
/// extension, at any depth; a module by its path under `Modules/`, which reads back as it is
/// written, an id it declares refused.
#[test]
fn an_id_is_the_declared_one_else_the_file_name_and_a_module_s_its_path() {
    let location = shipped("ISF/Blurs/Soft Blur.fs");
    let derived = |location: &EntryLocation, declared: Option<&str>| {
        let declared = declared.map(|id| EntryId::new(id).unwrap());
        LibraryEntry::derive_id(location, declared.as_ref())
    };
    assert_eq!(derived(&location, None).unwrap(), id("coollab::Soft Blur"));
    assert_eq!(
        derived(&location, Some("Blur")).unwrap(),
        id("coollab::Blur")
    );
    let module = shipped("Modules/noise/value.wgsl");
    let module_id = derived(&module, None).unwrap();
    assert_eq!(module_id.to_string(), "coollab::noise::value");
    assert_eq!(
        module_id.to_string().parse::<LibraryEntryId>().unwrap(),
        module_id
    );
    assert!(derived(&module, Some("Noise")).is_err());
}

/// A batch answers the versions it moved as they were just before it: an edited module's
/// importer's, an added entry's as absent; one moving nothing answers none.
#[test]
fn a_batch_answers_the_versions_it_moved() {
    let (mut lib, brick) = library_of_modules();
    let tinted = lib.entry_at(&brick).unwrap().id().clone();
    let before = lib.find(&tinted).unwrap().version_hash();
    let edited =
        LibraryEntry::of_module(&shipped("Modules/base.wgsl"), &BASE.replace("0.25", "0.75"))
            .unwrap();
    let moved = lib.apply([LibraryChange::Upsert(Box::new(edited.clone()))]);
    assert_eq!(moved.entry_version(&tinted, &lib), Some(before));
    assert_ne!(lib.find(&tinted).unwrap().version_hash(), before);

    let (generator, _) =
        LibraryEntry::read_isf_beside(Path::new("nodes"), &shipped("node.fs"), GENERATOR_ISF)
            .unwrap();
    let moved = lib.apply([LibraryChange::Upsert(Box::new(generator))]);
    assert_eq!(moved.entry_version(&id("coollab::node"), &lib), None);
    assert!(
        lib.apply([LibraryChange::Upsert(Box::new(edited))])
            .is_empty()
    );
}

/// A `name` is what the menus show, else the file's name: never part of the version.
#[test]
fn a_name_changes_the_display_name_and_not_the_version() {
    let mut lib = library();
    let isf = shipped("ISF/soft.fs");
    lib.add_or_replace_isf(&isf, GENERATOR_ISF.into()).unwrap();
    let entry = lib.entry_at(&isf).unwrap();
    assert_eq!(entry.display_name(), "soft");
    let version = entry.version_hash();
    lib.set_sidecar(
        &isf,
        Some(EntryDeclaration {
            name: Some("Soft Blur".to_owned()),
            ..EntryDeclaration::default()
        }),
    );
    let entry = lib.entry_at(&isf).unwrap();
    assert_eq!(entry.display_name(), "Soft Blur");
    assert_eq!(entry.id(), &id("coollab::soft"));
    assert_eq!(entry.version_hash(), version);
}

/// An entry's inputs *are* the slots its format declares, so an input the
/// format gives no slot to is simply absent - there is no second list
/// filtering it out.
#[test]
fn an_entrys_inputs_are_its_interfaces() {
    let mut lib = library();
    let location = shipped("post.fs");
    lib.add_or_replace_isf(&location, POST_PROCESS_ISF.into())
        .unwrap();

    let inputs = &lib.find(&id("coollab::post")).unwrap().interface().inputs;
    let ids: Vec<&str> = inputs
        .iter()
        .map(|input| input.contract.id.as_str())
        .collect();
    assert_eq!(ids, vec!["input_image", "render_size", "audio"]);
    assert_eq!(
        Some(&inputs[0].contract.slot_type()),
        DataType::COLOR_IMAGE.as_slot()
    );
}

#[test]
fn add_then_find_returns_the_entry() {
    let mut lib = library();
    let location = shipped("generator.fs");
    lib.add_or_replace_isf(&location, GENERATOR_ISF.into())
        .unwrap();
    assert_eq!(
        lib.find(&id("coollab::generator")).unwrap().location(),
        &location
    );
    assert_eq!(
        (lib.listed_entries())
            .filter(|entry| entry.location() == &location)
            .count(),
        1
    );
}

#[test]
fn replacing_an_entry_replaces_its_scene() {
    let mut lib = library();
    let location = shipped("node.fs");
    lib.add_or_replace_isf(&location, GENERATOR_ISF.into())
        .unwrap();
    // Its render size alone.
    assert_eq!(lib.entry_at(&location).unwrap().interface().inputs.len(), 1);

    lib.add_or_replace_isf(&location, POST_PROCESS_ISF.into())
        .unwrap();
    assert_eq!(lib.entry_at(&location).unwrap().interface().inputs.len(), 3);
    assert_eq!(
        (lib.listed_entries())
            .filter(|entry| entry.location() == &location)
            .count(),
        1,
        "replaced, not duplicated"
    );
}

/// A shader saved mid-edit must be rejected rather than listed as an
/// entry with no pins, which the editor would draw and the user would wire up.
#[test]
fn an_entry_that_does_not_parse_is_rejected() {
    let mut lib = library();
    let location = shipped("broken.fs");
    assert!(
        lib.add_or_replace_isf(&location, "not an ISF".into())
            .is_err()
    );
    assert!(lib.entry_at(&location).is_none());
}

/// A reload parses off the UI thread and inserts on it: inserting what
/// the library already has - a save that changed nothing - must not
/// change the revision, which would recompile the preview.
#[test]
fn inserting_an_entry_of_the_same_content_changes_nothing() {
    let mut lib = library();
    let location = shipped("node.fs");
    lib.add_or_replace_isf(&location, GENERATOR_ISF.into())
        .unwrap();
    let revision = lib.revision();

    let root = lib.root(Package::Coollab).unwrap();
    let (same, _) = LibraryEntry::read_isf_beside(root, &location, GENERATOR_ISF).unwrap();
    lib.add_or_replace_entry(same);
    assert_eq!(lib.revision(), revision);

    let root = lib.root(Package::Coollab).unwrap();
    let (changed, _) = LibraryEntry::read_isf_beside(root, &location, POST_PROCESS_ISF).unwrap();
    lib.add_or_replace_entry(changed);
    assert_ne!(lib.revision(), revision);
    assert_eq!(lib.entry_at(&location).unwrap().interface().inputs.len(), 3);
}

#[test]
fn remove_entry_clears_from_library() {
    let mut lib = library();
    let location = shipped("node.fs");
    lib.add_or_replace_isf(&location, GENERATOR_ISF.into())
        .unwrap();
    lib.remove_entry(&location);
    assert!(lib.entry_at(&location).is_none());
    assert!(lib.find(&id("coollab::node")).is_none());
}

#[test]
fn removing_an_unknown_entry_keeps_the_revision() {
    let mut lib = library();
    lib.add_or_replace_isf(&shipped("node.fs"), GENERATOR_ISF.into())
        .unwrap();
    let revision = lib.revision();
    lib.remove_entry(&shipped("missing.fs"));
    assert_eq!(lib.revision(), revision);
}

/// A library lists the built-in scenes from the start, by their labels, in the package
/// `coollab`, and a project's copy of one reads no file.
#[test]
fn a_library_lists_the_built_in_scenes() {
    let lib = library();
    for scene in built_in_scenes() {
        let entry = lib.find(&scene.entry_id().unwrap()).unwrap();
        assert_eq!(entry.id().package, Package::Coollab);
        assert_eq!(entry.display_name(), scene.label);
        assert_eq!(entry.source().files_by_name().count(), 0);
    }
}

#[test]
fn find_returns_none_for_unknown_id() {
    assert!(library().find(&id("coollab::missing")).is_none());
}

#[test]
fn entries_are_listed_by_id() {
    let mut lib = library();
    for path in ["zebra.fs", "Blurs/box.fs", "alpha.fs"] {
        lib.add_or_replace_isf(&shipped(path), GENERATOR_ISF.into())
            .unwrap();
    }
    let files: Vec<String> = (lib.listed_entries())
        .filter(|entry| matches!(entry.location(), EntryLocation::File { .. }))
        .map(|entry| entry.id().to_string())
        .collect();
    assert_eq!(files, ["coollab::alpha", "coollab::box", "coollab::zebra"]);
}

fn shown(lib: &SceneLibrary) -> Vec<LibraryEntryId> {
    lib.listed_entries()
        .map(|entry| entry.id().clone())
        .collect()
}

/// Nothing shadows anything: the user's entry and the shipped one of one id are both
/// listed, each in its package, whatever order they arrive in, and removing one leaves the
/// other.
#[test]
fn a_user_entry_and_a_shipped_one_of_one_id_are_both_listed() {
    let shipped_location = shipped("node.fs");
    let user_location = user("node.fs");
    for user_first in [false, true] {
        let mut lib = library().with_user_root("user");
        let order = if user_first {
            [&user_location, &shipped_location]
        } else {
            [&shipped_location, &user_location]
        };
        for location in order {
            lib.add_or_replace_isf(location, GENERATOR_ISF.into())
                .unwrap();
        }
        assert!(shown(&lib).contains(&id("user::node")));
        assert!(shown(&lib).contains(&id("coollab::node")));
        assert!(lib.verify_ids().is_ok());

        lib.remove_entry(&user_location);
        assert!(shown(&lib).contains(&id("coollab::node")));
        assert!(lib.find(&id("user::node")).is_none());
    }
}

/// A Brick of a position computing a colour, its code `wgsl`.
fn brick_of(wgsl: &str) -> String {
    format!(
        r#"
```json5
{{
    outputs: [{{id: "main", type: {{parameters: ["Position2D"], returns: {{type: "Color", space: "linear_srgb", alpha: "Premultiplied"}}}}, role: "generator.output"}}],
}}
```

```wgsl
{wgsl}
```
"#
    )
}

const TINTED: &str =
    "import coollab::colors::tinted;\nfn main(p: vec2f) -> vec4f { return tinted(p.x); }";
const COLORS: &str =
    "import coollab::base::base;\nfn tinted(x: f32) -> vec4f { return base() * x; }";
const BASE: &str = "fn base() -> vec4f { return vec4f(1.0, 0.5, 0.25, 1.0); }";

fn add_module(lib: &mut SceneLibrary, location: &EntryLocation, text: &str) {
    lib.add_or_replace_entry(LibraryEntry::of_module(location, text).unwrap());
}

fn add_brick(lib: &mut SceneLibrary, location: &EntryLocation, text: &str) -> Result<()> {
    let modules = SharedModuleResolver::new(lib.modules().as_ref().clone());
    let (entry, _) = LibraryEntry::of_brick(location, text, &modules)?;
    lib.add_or_replace_entry(entry);
    Ok(())
}

/// The library of a Brick importing `coollab::colors`, which imports
/// `coollab::base`.
fn library_of_modules() -> (SceneLibrary, EntryLocation) {
    let mut lib = library();
    add_module(&mut lib, &shipped("Modules/colors.wgsl"), COLORS);
    add_module(&mut lib, &shipped("Modules/base.wgsl"), BASE);
    let brick = shipped("Tinted.clbbrick");
    add_brick(&mut lib, &brick, &brick_of(TINTED)).unwrap();
    (lib, brick)
}

/// A Brick's code is verified with its imports resolved through the
/// library's modules: refused where no module is there, read where one
/// is, and its graph compiles.
#[test]
fn a_brick_importing_a_library_module_compiles() {
    let mut empty = library();
    assert!(add_brick(&mut empty, &shipped("Tinted.clbbrick"), &brick_of(TINTED)).is_err());

    let (lib, brick) = library_of_modules();
    let CopySource::Scene(SceneCopySource::Brick(text)) = lib.entry_at(&brick).unwrap().source()
    else {
        panic!("not a Brick");
    };
    let modules = SharedModuleResolver::new(lib.modules().as_ref().clone());
    let graph = coollab_formats::read_brick(text.text(), &modules)
        .unwrap()
        .graph(
            "tinted",
            &slots::BoundTypes::default(),
            &compiler::OutputsAs::Computed,
        )
        .unwrap();
    let tasks = tasks::Tasks::new(tasks::Config {
        worker_stack_size: Some(shader_utils::NAGA_STACK_SIZE),
        ..tasks::Config::default()
    })
    .unwrap();
    let compiled = tasks.run_and_wait("compile", |task| async move {
        compiler::compile_root(Box::new(graph), CompileDebugOptions::current(), &task).await
    });
    tasks.shutdown();
    compiled.unwrap();
}

/// A module's edit is a new version of every entry importing it, through
/// any module between them, and of nothing else.
#[test]
fn a_module_edit_gives_its_importers_new_versions() {
    let (mut lib, brick) = library_of_modules();
    let other = shipped("node.fs");
    lib.add_or_replace_isf(&other, GENERATOR_ISF.into())
        .unwrap();
    let version = |lib: &SceneLibrary, at: &EntryLocation| lib.entry_at(at).unwrap().version_hash();
    let colors = shipped("Modules/colors.wgsl");
    let before = [
        version(&lib, &brick),
        version(&lib, &colors),
        version(&lib, &other),
    ];

    add_module(
        &mut lib,
        &shipped("Modules/base.wgsl"),
        &BASE.replace("0.25", "0.75"),
    );
    assert_ne!(version(&lib, &brick), before[0]);
    assert_ne!(version(&lib, &colors), before[1]);
    assert_eq!(version(&lib, &other), before[2]);
}

fn module_path(path: &str) -> ModulePath {
    path.parse().unwrap()
}

/// The importers of a module are the entries whose imports reach it, through another module
/// or invalid for lack of one - what it imported while invalid forgotten once it
/// loads. An entry importing none of them is never listed.
#[test]
fn the_importers_of_a_module_are_the_entries_reaching_it() {
    let (mut lib, brick) = library_of_modules();
    let colors = shipped("Modules/colors.wgsl");
    add_brick(
        &mut lib,
        &shipped("Plain.clbbrick"),
        &brick_of("fn main(p: vec2f) -> vec4f { return vec4f(p.x); }"),
    )
    .unwrap();
    let lacking = shipped("Lacking.clbbrick");
    let lacking_text = brick_of(
        r"import coollab::base::base;
import coollab::extra::extra;
fn main(p: vec2f) -> vec4f { return base() * extra(); }",
    );
    let modules = SharedModuleResolver::new(lib.modules().as_ref().clone());
    let invalid = LibraryEntry::of_brick(&lacking, &lacking_text, &modules).unwrap_err();
    // A module that never loaded passes the walk on to what imports it.
    let broken = shipped("Modules/broken.wgsl");
    let through_broken = shipped("ThroughBroken.clbbrick");
    lib.apply([
        LibraryChange::Invalid {
            location: lacking.clone(),
            error: invalid.error,
            imports: invalid.imports,
        },
        LibraryChange::Invalid {
            location: broken.clone(),
            error: user_error!("broken"),
            imports: Some(vec![module_path("coollab::base")]),
        },
        LibraryChange::Invalid {
            location: through_broken.clone(),
            error: user_error!("broken"),
            imports: Some(vec![module_path("coollab::broken")]),
        },
    ]);

    let index = lib.import_index();
    assert_eq!(
        index.importers_of(&[module_path("coollab::base")]),
        BTreeSet::from([
            brick.clone(),
            colors.clone(),
            lacking.clone(),
            broken,
            through_broken
        ])
    );
    assert_eq!(
        index.importers_of(&[module_path("coollab::colors")]),
        BTreeSet::from([brick])
    );
    let extra = module_path("coollab::extra");
    assert_eq!(
        index.importers_of(std::slice::from_ref(&extra)),
        BTreeSet::from([lacking.clone()])
    );

    // Fixed by importing it no more: what it imported while invalid is forgotten.
    add_brick(&mut lib, &lacking, &brick_of(TINTED)).unwrap();
    assert!(lib.import_index().importers_of(&[extra]).is_empty());
}

/// A batch of changes works out the versions once all of them are made: a Brick added before
/// the modules it imports, in one batch, has the version it has added after them.
#[test]
fn a_batch_derives_the_versions_of_all_its_changes() {
    let (expected, brick) = library_of_modules();
    let entry = |path: &str| expected.entry_at(&shipped(path)).unwrap().clone();
    let mut lib = library();
    lib.apply([
        LibraryChange::Upsert(Box::new(entry("Tinted.clbbrick"))),
        LibraryChange::Upsert(Box::new(entry("Modules/colors.wgsl"))),
        LibraryChange::Upsert(Box::new(entry("Modules/base.wgsl"))),
    ]);
    let version = |lib: &SceneLibrary| lib.entry_at(&brick).unwrap().version_hash();
    assert_eq!(version(&lib), version(&expected));
    assert!(
        lib.module_entries(&module_path("coollab::base"))
            .next()
            .is_some()
    );
}

/// A module is named by its path in its library's `Modules/`, in snake_case, its package its
/// library's: `Modules/random.wgsl` of the shipped library is `coollab::random`, which an
/// import resolves to.
#[test]
fn a_module_is_named_from_its_librarys_modules_folder() {
    assert!(LibraryEntry::of_module(&shipped("Shapes/colors.wgsl"), BASE).is_err());
    assert!(LibraryEntry::of_module(&shipped("Modules/Colors.wgsl"), BASE).is_err());
    let mut lib = library().with_user_root("user");
    add_module(&mut lib, &shipped("Modules/random.wgsl"), BASE);
    add_module(&mut lib, &shipped("Modules/noise/value.wgsl"), BASE);
    add_module(&mut lib, &user("Modules/random.wgsl"), COLORS);
    for (path, text) in [
        ("coollab::random", BASE),
        ("coollab::noise::value", BASE),
        ("user::random", COLORS),
    ] {
        let resolved = lib
            .modules()
            .resolve(&module_path(path), &GenericBindings::default())
            .unwrap();
        assert_eq!(resolved.map(|module| module.wgsl).as_deref(), Some(text));
        let entry = lib.module_entries(&module_path(path)).next().unwrap();
        assert_eq!(entry.id().to_string(), path);
    }
}

/// A module written once per dimension, a folder of `2d.wgsl` and `3d.wgsl`, is one module,
/// resolved to the file of its importer's dimension, refused to code of no dimension; its two
/// files are entries apart, and an edit to either is a new version of its importers.
#[test]
fn a_module_written_per_dimension_resolves_to_its_importer_s_dimension() {
    let mut lib = library();
    add_module(&mut lib, &shipped("Modules/dimension/2d.wgsl"), BASE);
    add_module(&mut lib, &shipped("Modules/dimension/3d.wgsl"), COLORS);
    let path = module_path("coollab::dimension");
    let resolved = |dimension| {
        let module = (lib
            .modules()
            .resolve(&path, &GenericBindings::of_dimension(dimension)))
        .unwrap()
        .unwrap();
        module.wgsl.to_string()
    };
    assert_eq!(resolved(Some(Dimension::Two)), BASE);
    assert_eq!(resolved(Some(Dimension::Three)), COLORS);
    assert!(
        lib.modules()
            .resolve(&path, &GenericBindings::default())
            .is_err()
    );
    let ids: Vec<String> = (lib.module_entries(&path))
        .map(|entry| entry.id().to_string())
        .collect();
    assert_eq!(ids, ["coollab::dimension::2d", "coollab::dimension::3d"]);
    let version = lib.module_version(&path).unwrap();
    add_module(&mut lib, &shipped("Modules/dimension/3d.wgsl"), BASE);
    assert_ne!(lib.module_version(&path).unwrap(), version);
}

/// A Brick playing simulation roles is a rule: a scene, whose pins in a particle scene are its
/// inputs and its `drive_<role>` toggles.
#[test]
fn a_brick_playing_simulation_roles_is_a_rule_entry() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path();
    let rule = r#"
```json5
{
    inputs: [{id: "strength", type: "Number", default: 1}],
    outputs: [{role: "evolve", type: {parameters: [{role: "velocity"}], returns: {role: "velocity"}}}],
}
```

```wgsl
fn evolve(velocity: Vector) -> Vector { return velocity * strength(); }
```
"#;
    std::fs::write(folder.join("damp.clbbrick"), rule).unwrap();
    let location = shipped("damp.clbbrick");
    let (entry, _) =
        LibraryEntry::read(root.path(), &location, &SharedModuleResolver::none()).unwrap();
    let to_place = entry.to_place().unwrap();
    assert!(to_place.is_rule());
    assert!(!to_place.can_be_placed_as_scene());
    let pins = entry.rule().unwrap().interface_in(Dimension::Two);
    let inputs: Vec<&str> = (pins.ready().unwrap().inputs.iter())
        .map(|input| input.contract.id.as_str())
        .collect();
    assert_eq!(inputs, ["strength", "drive_velocity"]);
}

/// An edited vertex shader is a new version of its scene, so a project's
/// copy of it offers the update.
#[test]
fn the_version_hash_covers_the_vertex_shader() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path();
    let location = shipped("a.fs");
    let hash = || {
        let (entry, _) =
            LibraryEntry::read_isf_beside(root.path(), &location, GENERATOR_ISF).unwrap();
        entry.version_hash()
    };
    let without = hash();
    std::fs::write(folder.join("a.vs"), "void main() {}").unwrap();
    let with = hash();
    std::fs::write(folder.join("a.vs"), "void main() { }").unwrap();
    assert_ne!(with, without);
    assert_ne!(hash(), with);
}

/// A sidecar adds to what an ISF says of itself, and gives an image,
/// which says nothing, metadata of its own.
#[test]
fn a_sidecar_adds_to_what_the_file_declares() {
    let root = tempfile::tempdir().unwrap();
    let isf = r#"/*{ "DESCRIPTION": "Softens", "CATEGORIES": ["Blur"], "INPUTS": [] }*/
void main() { gl_FragColor = vec4(1.0); }"#;
    std::fs::write(root.path().join("soft.fs"), isf).unwrap();
    std::fs::write(
        root.path().join("soft.fs.clbmeta"),
        "{ categories: ['Mine'], keywords: ['smooth'] }",
    )
    .unwrap();
    let mut lib = SceneLibrary::new(root.path()).unwrap();
    let read = |lib: &mut SceneLibrary, name: &str| {
        let (entry, _) =
            LibraryEntry::read(root.path(), &shipped(name), &SharedModuleResolver::none()).unwrap();
        lib.add_or_replace_entry(entry);
        let sidecar = read_sidecar_of(&root.path().join(name)).unwrap();
        lib.set_sidecar(&shipped(name), sidecar);
        lib.entry_at(&shipped(name)).unwrap().metadata().clone()
    };
    let metadata = read(&mut lib, "soft.fs");
    assert!(metadata.categories.iter().eq(["Blur", "Mine"]));
    assert!(metadata.keywords.iter().eq(["smooth"]));
    assert_eq!(metadata.description.as_deref(), Some("Softens"));

    // Only hashed, never decoded, while it is read.
    std::fs::write(root.path().join("logo.png"), "pixels").unwrap();
    std::fs::write(
        root.path().join("logo.png.clbmeta"),
        "{ categories: ['Logos'] }",
    )
    .unwrap();
    assert!(read(&mut lib, "logo.png").categories.iter().eq(["Logos"]));
}

/// A sidecar is no part of what the entry is: setting it changes the
/// metadata, and neither its version nor its pins.
#[test]
fn a_new_sidecar_changes_the_metadata_and_not_the_version() {
    let mut lib = library();
    let location = shipped("node.fs");
    lib.add_or_replace_isf(&location, GENERATOR_ISF.into())
        .unwrap();
    let version = lib.entry_at(&location).unwrap().version_hash();
    let revision = lib.revision();
    let keywords =
        |lib: &SceneLibrary| lib.entry_at(&location).unwrap().metadata().keywords.clone();

    let sidecar = EntryDeclaration {
        metadata: EntryMetadata {
            keywords: BTreeSet::from(["glow".to_owned()]),
            ..EntryMetadata::default()
        },
        ..EntryDeclaration::default()
    };
    lib.set_sidecar(&location, Some(sidecar.clone()));
    assert!(keywords(&lib).iter().eq(["glow"]));
    assert_eq!(lib.entry_at(&location).unwrap().version_hash(), version);
    assert_ne!(lib.revision(), revision);

    let revision = lib.revision();
    lib.set_sidecar(&location, Some(sidecar));
    assert_eq!(lib.revision(), revision, "the same sidecar changes nothing");

    lib.add_or_replace_isf(&location, POST_PROCESS_ISF.into())
        .unwrap();
    assert!(
        keywords(&lib).iter().eq(["glow"]),
        "a new version keeps the sidecar"
    );
}
