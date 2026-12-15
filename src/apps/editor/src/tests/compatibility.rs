//! Every release's projects still open: each release keeps a project placing everything it
//! offers in `fixtures/projects/<version>` ([`write_this_release_s_project`]), and this build
//! opens each one without an error, but those an old copy of an entry may show until its user
//! updates it, each carrying a typed attachment saying so. What may change between versions, and
//! how an old shape is read: `guidelines/GENERAL.md`.

use super::load_shipped_entries;
use super::particles::add_particle_scene;
use super::project::{files_under, folder};
use crate::command::commands::graph::{AddNode, Connect};
use crate::command::commands::{Placing, SceneToRun, process, project, scene};
use crate::command::{CommandCompletion, CommandOutput};
use crate::document::{NodeId, SceneId};
use crate::placeable::{self, PlaceAt};
use crate::test_harness::TestEditor;
use coollab_formats::ui_graph::ParticleHint;
use coollab_formats::{Audience, built_in_scenes};
use egui::Pos2;
use egui_noodle::{InPin, OutPin};
use scene_format::InterfaceState;
use slots::{LibraryEntryId, NoArchetype, OldPartName, RuleFromBeforeDerivedVelocity};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Where each release's project is kept, in a folder named by its version.
fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/projects")
}

#[test]
fn every_release_s_project_still_opens() {
    let mut releases: Vec<PathBuf> = std::fs::read_dir(fixtures())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    releases.sort();
    let version = env!("CARGO_PKG_VERSION");
    assert!(
        releases.iter().any(|release| release.ends_with(version)),
        "no project of {version}, this build's version: once it is bumped, keep its project \
         with `cargo test -p editor --features test-support --lib write_this_release_s_project -- --ignored`"
    );
    for release in releases {
        let mut editor = TestEditor::new();
        editor.expect_errors_carrying::<ParticleHint>();
        // An older copy of a shipped rule may be refused until its user updates it from the
        // library, as `guidelines/GENERAL.md` allows.
        editor.expect_errors_carrying::<RuleFromBeforeDerivedVelocity>();
        // An older copy of a shipped scene playing no archetype is refused, and one writing a
        // role by its old name warned of, until its user updates it from the library.
        editor.expect_errors_carrying::<NoArchetype>();
        editor.expect_errors_carrying::<OldPartName>();
        // A copy: opening tidies the project's history up, which would rewrite the fixture.
        let opened = tempfile::tempdir().unwrap();
        for file in files_under(&release) {
            let copy = opened.path().join(file.strip_prefix(&release).unwrap());
            utils::create_parent_folder(&copy).unwrap();
            std::fs::copy(&file, &copy).unwrap();
        }
        editor
            .run_command(project::Open {
                path: opened.path().to_owned(),
            })
            .unwrap();
        editor.settle();

        assert_eq!(folder(&editor), opened.path(), "{}", release.display());
        let mut placed = 0;
        for (_, _, scene) in editor.document().authored_scenes() {
            for (id, node) in scene.nodes() {
                placed += 1;
                if let InterfaceState::Failed(error) = node.payload.derived().interface_state()
                    && error.find::<RuleFromBeforeDerivedVelocity>().is_none()
                    && error.find::<NoArchetype>().is_none()
                {
                    panic!("{}: UiNode {id} does not load: {error}", release.display());
                }
            }
        }
        assert!(placed > 0, "{} opened empty", release.display());
        // Dropped, the editor fails the test on any error it surfaced while opening it.
    }
}

/// Keeps a project of this build's version, written in a new folder of [`fixtures`]: one UiNode
/// of each entry a graph scene and a particle scene offer, of what ships, an imported image and
/// table, and some wires between them.
#[test]
#[ignore = "run by `/release`, to keep the project of the version it releases"]
fn write_this_release_s_project() {
    let destination = fixtures().join(env!("CARGO_PKG_VERSION"));
    assert!(
        !destination.exists(),
        "{} is already kept: a release's project is never rewritten, it is what that release saved",
        destination.display()
    );
    let mut editor = TestEditor::new();
    // The test library's entries, and the built-in scenes only tests place, are nothing a
    // user's project holds.
    let mut shipped: BTreeSet<LibraryEntryId> = (load_shipped_entries(&mut editor, |_| true))
        .into_iter()
        .map(|(_, id)| id)
        .collect();
    shipped.extend(
        (built_in_scenes().iter())
            .filter(|scene| scene.audience == Audience::Users)
            .map(|scene| scene.entry_id().unwrap()),
    );
    // Kept until the project is written: it watches the files it imported from there.
    let picked = tempfile::tempdir().unwrap();
    let image = picked.path().join("image.png");
    image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 128, 0, 255]))
        .save(&image)
        .unwrap();
    let table = picked.path().join("table.csv");
    std::fs::write(&table, "name,size\nfirst,1\nsecond,2\n").unwrap();
    editor
        .run_command(project::Import {
            paths: vec![image, table],
            large_files: None,
            place_at: None,
        })
        .unwrap();
    editor.settle();
    let first = editor.shown_scene();
    let graph = editor.add_blank_graph_scene();
    let particles = add_particle_scene(&mut editor);
    for scene in [graph, particles] {
        place_everything(&mut editor, scene, &shipped);
    }
    // Shown when it opens: its Output alone, which compiles, unlike UiNodes wired at random.
    editor.run_command(scene::Show { scene: first }).unwrap();
    editor.settle();

    let written = folder(&editor);
    editor.run_command(process::Quit).unwrap();
    editor.step_until("the editor may exit", |editor| editor.may_exit());
    // What the UiNodes wired at random said: that they do not compile, mostly.
    while editor.take_error().is_some() {}
    for file in files_under(&written) {
        let kept = destination.join(file.strip_prefix(&written).unwrap());
        utils::create_parent_folder(&kept).unwrap();
        std::fs::copy(&file, &kept).unwrap();
    }
    drop(picked);
}

/// One UiNode of each entry `scene` offers, of the library's only those in `shipped`, each wired
/// from the one placed before it where the first output of one plugs into the first input of
/// the other.
fn place_everything(editor: &mut TestEditor, scene: SceneId, shipped: &BTreeSet<LibraryEntryId>) {
    let placings: Vec<Placing> =
        (placeable::entries(editor.document(), editor.scene_library(), scene).into_iter())
            .filter(|entry| entry.placeable_here.is_ok())
            .map(|entry| entry.placing)
            .filter(|placing| match placing {
                Placing::Scene(SceneToRun::Library(entry)) => shipped.contains(entry),
                Placing::Scene(SceneToRun::Scene(_)) | Placing::Pack(_) | Placing::Intrinsic(_) => {
                    true
                }
            })
            .collect();
    let mut previous: Option<NodeId> = None;
    for (index, placing) in placings.into_iter().enumerate() {
        let top_left = Pos2::new((index % 8) as f32 * 300.0, (index / 8) as f32 * 300.0);
        let placed = editor.try_run_command(AddNode {
            placing,
            place_at: PlaceAt::Free { scene, top_left },
            input: None,
        });
        let Ok(CommandCompletion::Done(CommandOutput::Node(node))) = placed else {
            continue;
        };
        if let Some(previous) = previous {
            let document = editor.document();
            let output = (document
                .node(previous)
                .unwrap()
                .payload
                .derived()
                .output_pins()
                .first())
            .map(|pin| pin.id);
            let input = (document
                .node(node)
                .unwrap()
                .payload
                .derived()
                .input_pins()
                .first())
            .map(|pin| pin.id);
            if let (Some(output), Some(input)) = (output, input) {
                // Refused where the types do not plug: no wire then.
                let _ = editor.try_run_command(Connect {
                    from: OutPin {
                        node: previous,
                        output,
                    },
                    to: InPin { node, input },
                    quick_fix: None,
                });
            }
        }
        previous = Some(node);
    }
}
