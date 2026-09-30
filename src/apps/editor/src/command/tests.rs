//! Commands run end to end through `execute`, against a real egui context:
//! what the command layer promises beyond what each edit does alone.

use super::commands;
use super::*;
use crate::document::test_support::*;
use crate::node_graph::NodeGraphState;
use compiler_frontend::nodeslib::NodesLibrary;
use egui::Pos2;
use egui_noodle::Wire;
use std::collections::BTreeSet;

/// Tests render nothing, so there is no preview to screenshot.
struct NoPreview;

impl PreviewSource for NoPreview {
    fn has_preview(&self) -> bool {
        false
    }

    fn last_frame_png(&mut self) -> Result<Vec<u8>> {
        Err("no preview in tests".into())
    }

    fn render_png(&mut self, _size: utils::ImageSize) -> Result<Vec<u8>> {
        Err("no preview in tests".into())
    }
}

/// Everything a `CommandContext` borrows, owned in one place so a test can
/// run several commands against the same editor state.
struct Editor {
    document: Document,
    library: NodesLibrary,
    node_graph: NodeGraphState,
    nodes_menu_request: Option<NodesMenuRequest>,
    palette: Palette,
    debug_menu: DebugMenu,
    node_ids: NodeIdMinter,
    history: History,
    egui: egui::Context,
}

impl Editor {
    fn new() -> Self {
        Self {
            document: Document::new(),
            library: library(),
            node_graph: NodeGraphState::new(),
            nodes_menu_request: None,
            palette: Palette::default(),
            debug_menu: DebugMenu::default(),
            node_ids: NodeIdMinter::new().unwrap(),
            history: History::new(),
            egui: egui::Context::default(),
        }
    }

    /// Runs one top-level command inside an egui frame, as the app does.
    fn run(&mut self, command: impl Command + 'static) -> Result<CommandCompletion> {
        self.run_boxed(Box::new(command))
    }

    fn run_boxed(&mut self, command: Box<dyn Command>) -> Result<CommandCompletion> {
        let mut outcome = None;
        let mut command = Some(command);
        let mut no_preview = NoPreview;
        let egui = self.egui.clone();
        egui.run_ui(Default::default(), |ui| {
            let Some(command) = command.take() else {
                return;
            };
            let mut ctx = CommandContext::new(
                &mut self.document,
                &self.library,
                &mut self.node_graph,
                &mut self.nodes_menu_request,
                &mut self.palette,
                &mut self.debug_menu,
                &mut self.node_ids,
                &mut no_preview,
                None,
                None,
                ui,
                &mut self.history,
            );
            outcome = Some(execute(command, &mut ctx));
        })
        .drop_without_applying_deltas();
        outcome.expect("the closure ran")
    }

    /// Runs a command that must succeed and hand back a node.
    fn node(&mut self, command: impl Command + 'static) -> NodeId {
        match self.run(command).unwrap() {
            CommandCompletion::Done(CommandOutput::Node(id)) => id,
            other => panic!("expected a node, got {other:?}"),
        }
    }

    fn add(&mut self, name: &str) -> NodeId {
        self.node(commands::graph::AddNode {
            definition: def_id(name),
            pos: Pos2::ZERO,
        })
    }

    fn connect(&mut self, from: NodeId, to: NodeId, input_name: &str) {
        self.run(commands::graph::Connect {
            from: image_output(from),
            to: input(to, input_name),
        })
        .unwrap();
    }

    fn undo(&mut self) {
        self.run(commands::history::Undo).unwrap();
    }

    fn redo(&mut self) {
        self.run(commands::history::Redo).unwrap();
    }

    fn wires(&self) -> BTreeSet<Wire<NodeId>> {
        self.document.graph().wires().iter().copied().collect()
    }

    fn nodes(&self) -> BTreeSet<NodeId> {
        self.document.graph().nodes().map(|(id, _)| id).collect()
    }
}

/// Connect A->X, connect B->X on an input that holds one wire, undo: A->X is
/// back and B->X is gone. The displacement is the command's decomposition,
/// and this is the case that would silently lose a wire if it were wrong.
#[test]
fn undoing_a_displacing_connect_restores_the_displaced_wire() {
    let mut editor = Editor::new();
    let a = editor.add("generator.fs");
    let b = editor.add("generator.fs");
    let x = editor.add("post.fs");
    editor.connect(a, x, "inputImage");
    editor.connect(b, x, "inputImage");
    assert_eq!(editor.wires(), [wire(b, x, "inputImage")].into());

    editor.undo();
    assert_eq!(editor.wires(), [wire(a, x, "inputImage")].into());
    editor.redo();
    assert_eq!(editor.wires(), [wire(b, x, "inputImage")].into());
}

/// Deleting the middle of a chain bridges its ends; undoing puts the node
/// back under its own id with every wire it had, and drops the bridge.
#[test]
fn undoing_a_delete_restores_the_node_under_its_id_with_its_wires() {
    let mut editor = Editor::new();
    let a = editor.add("generator.fs");
    let b = editor.add("float_then_image.fs");
    let c = editor.add("post.fs");
    editor.connect(a, b, "inputImage");
    editor.connect(b, c, "inputImage");
    let before = (editor.nodes(), editor.wires());

    let bridge = wire(a, c, "inputImage");
    editor
        .run(commands::graph::Delete {
            nodes: vec![b],
            wires: vec![],
            bridges: vec![bridge],
        })
        .unwrap();
    assert!(!editor.nodes().contains(&b));
    assert_eq!(editor.wires(), [bridge].into());

    editor.undo();
    assert_eq!((editor.nodes(), editor.wires()), before);
    // And a node added afterwards is a fresh one, not the restored id.
    let d = editor.add("generator.fs");
    assert_ne!(d, b);
}

/// Connecting a wire that is already there must not cost an undo step: the
/// next Ctrl+Z has to reach the previous real edit.
#[test]
fn a_command_that_changes_nothing_records_no_entry() {
    let mut editor = Editor::new();
    let a = editor.add("generator.fs");
    let x = editor.add("post.fs");
    editor.connect(a, x, "inputImage");
    editor.connect(a, x, "inputImage");

    editor.undo();
    assert!(
        editor.wires().is_empty(),
        "the undo reached the connect itself"
    );
}

/// A splice is one entry: undoing it removes the node *and* puts the wire
/// back, in one press.
#[test]
fn a_splice_undoes_in_one_step() {
    let mut editor = Editor::new();
    let a = editor.add("generator.fs");
    let c = editor.add("post.fs");
    editor.connect(a, c, "inputImage");
    let before = (editor.nodes(), editor.wires());

    let b = editor.node(commands::graph::InsertNodeIntoWire {
        definition: def_id("float_then_image.fs"),
        wire: wire(a, c, "inputImage"),
        center: Pos2::new(100.0, 0.0),
    });
    assert_eq!(
        editor.wires(),
        [wire(a, b, "inputImage"), wire(b, c, "inputImage")].into()
    );

    editor.undo();
    assert_eq!((editor.nodes(), editor.wires()), before);
}

/// A drag arrives as one `MoveNodes` per frame; they coalesce, and the
/// `EndEntry` on release closes the entry so the next drag is its own.
#[test]
fn a_drag_is_one_undo_entry_and_lands_back_where_it_began() {
    let mut editor = Editor::new();
    let a = editor.add("generator.fs");
    let moves = |x: f32| commands::graph::MoveNodes {
        moves: vec![egui_noodle::NodeMove {
            id: a,
            to: Pos2::new(x, 0.0),
        }],
    };
    let key = moves(0.0).coalesce_key();
    for x in [10.0, 20.0, 30.0] {
        editor.run(moves(x)).unwrap();
    }
    editor
        .run(commands::history::EndEntry { key: key.clone() })
        .unwrap();
    for x in [40.0, 50.0] {
        editor.run(moves(x)).unwrap();
    }
    editor.run(commands::history::EndEntry { key }).unwrap();

    editor.undo();
    assert_eq!(editor.document.graph().node(a).unwrap().pos.x, 30.0);
    editor.undo();
    assert_eq!(editor.document.graph().node(a).unwrap().pos.x, 0.0);
}

/// A composite nested in a composite is still one entry - the case a bool
/// "in a group" flag would get wrong by closing the outer entry early.
#[test]
fn a_batch_of_batches_is_one_undo_entry() {
    let mut editor = Editor::new();
    let add = |name: &str| -> Box<dyn Command> {
        Box::new(commands::graph::AddNode {
            definition: def_id(name),
            pos: Pos2::ZERO,
        })
    };
    editor
        .run(commands::history::Batch {
            label: "outer".to_owned(),
            commands: vec![
                add("generator.fs"),
                Box::new(commands::history::Batch {
                    label: "inner".to_owned(),
                    commands: vec![add("generator.fs"), add("post.fs")],
                }),
            ],
        })
        .unwrap();
    assert_eq!(editor.nodes().len(), 3);

    editor.undo();
    assert!(editor.nodes().is_empty(), "one press undid all three");
}

/// A batch whose step cannot run leaves the document as it was.
#[test]
fn a_failing_batch_leaves_the_document_untouched() {
    let mut editor = Editor::new();
    let a = editor.add("generator.fs");
    let before = (editor.nodes(), editor.wires());

    let outcome = editor.run(commands::history::Batch {
        label: "broken".to_owned(),
        commands: vec![
            Box::new(commands::graph::AddNode {
                definition: def_id("generator.fs"),
                pos: Pos2::ZERO,
            }),
            // Connecting a node to itself is refused.
            Box::new(commands::graph::Connect {
                from: image_output(a),
                to: input(a, "inputImage"),
            }),
        ],
    });
    assert!(outcome.is_err());
    assert_eq!((editor.nodes(), editor.wires()), before);
    // And nothing was left on the undo stack from the failed attempt.
    editor.undo();
    assert!(
        editor.nodes().is_empty(),
        "the undo reached the earlier add"
    );
}

/// Each step answers in its own slot, so a script adding several nodes
/// learns every id, not just the last.
#[test]
fn a_batch_answers_one_output_per_step() {
    let mut editor = Editor::new();
    let add = || -> Box<dyn Command> {
        Box::new(commands::graph::AddNode {
            definition: def_id("generator.fs"),
            pos: Pos2::ZERO,
        })
    };
    let outcome = editor
        .run(commands::history::Batch {
            label: "add two".to_owned(),
            commands: vec![add(), add()],
        })
        .unwrap();
    let CommandCompletion::Done(CommandOutput::Batch(outputs)) = outcome else {
        panic!("expected a batch's outputs, got {outcome:?}");
    };
    let [CommandOutput::Node(first), CommandOutput::Node(second)] = outputs.as_slice() else {
        panic!("expected two nodes, got {outputs:?}");
    };
    assert_eq!(editor.nodes(), [*first, *second].into());
}

/// An undo inside a batch would step the history outside the batch's own
/// entry; a screenshot would show the editor from before the batch. Refused
/// before anything runs.
#[test]
fn a_batch_refuses_every_step_that_is_not_an_edit() {
    let mut editor = Editor::new();
    editor.add("generator.fs");
    let before = editor.nodes();
    for refused in [
        Box::new(commands::history::Undo) as Box<dyn Command>,
        Box::new(commands::window::Screenshot),
        Box::new(commands::document::Dump),
        Box::new(commands::palette::Open),
    ] {
        let outcome = editor.run(commands::history::Batch {
            label: "refused".to_owned(),
            commands: vec![
                Box::new(commands::graph::AddNode {
                    definition: def_id("generator.fs"),
                    pos: Pos2::ZERO,
                }),
                refused,
            ],
        });
        assert!(outcome.is_err());
        assert_eq!(editor.nodes(), before);
    }
}

/// An unavailable command is a routine answer with a reason, not an error,
/// and it does nothing.
#[test]
fn an_unavailable_command_is_refused_with_a_reason() {
    let mut editor = Editor::new();
    let outcome = editor.run(commands::history::Undo).unwrap();
    assert!(matches!(outcome, CommandCompletion::Unavailable { .. }));

    let a = editor.add("generator.fs");
    let outcome = editor.run(commands::graph::Connect {
        from: image_output(a),
        to: input(a, "inputImage"),
    });
    assert!(matches!(outcome, Ok(CommandCompletion::Unavailable { .. })));
    assert!(editor.wires().is_empty());
}

/// Redo must not recreate a wire into an input the shader has since lost.
#[test]
fn redo_does_not_resurrect_a_wire_into_an_input_the_shader_lost() {
    let mut editor = Editor::new();
    let a = editor.add("generator.fs");
    let x = editor.add("float_then_image.fs");
    editor.connect(a, x, "amount");
    editor.undo();
    // `amount` is gone from the shader.
    editor
        .library
        .add_or_replace_node(
            &def_id("float_then_image.fs"),
            POST_PROCESS_WITH_AUDIO.into(),
        )
        .unwrap();

    editor.redo();
    assert!(editor.wires().is_empty());
}

/// The palette offers exactly the commands a user can run with nothing else
/// to hand, and every one of them says whether it can run right now.
#[test]
fn every_palette_command_judges_its_availability() {
    let mut editor = Editor::new();
    for command in commands::palette_commands() {
        let outcome = editor.run_boxed(command);
        assert!(outcome.is_ok());
    }
}
