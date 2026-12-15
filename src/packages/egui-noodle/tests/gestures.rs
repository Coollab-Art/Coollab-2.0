//! The gestures, driven with real pointer and key input through a headless
//! egui, checked on the events the canvas emits and the graph they build.
//! What a gesture *does* is settled by `docs/shortcuts.md`, whatever the
//! canvas ends up looking like; the geometry behind it (snapping, view math,
//! wire routing) is unit-tested in the modules themselves.

#![expect(clippy::unwrap_used, reason = "test code, outside a #[test] function")]

use egui::accesskit::Role;
use egui::{Color32, Event, Key, Modifiers, PointerButton, Pos2, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use egui_noodle::{
    AnyPin, Canvas, CanvasEvent, CanvasStyle, ConnectionPolicy, Graph, InPin, InputId, InputSpec,
    MovePhase, NodeContent, NodeShape, OutPin, OutputId, OutputSpec, PinLook, PinShape, Selection,
    Tip, Wire, testing,
};

/// Every node has one input and one output, and a value to drag in its body.
struct Content<'a> {
    value: &'a mut f32,
    /// Answers `may_connect` for every pair.
    wires_allowed: bool,
    /// Whether a node goes into any wire it is dragged over.
    insertions_allowed: bool,
    /// What every wire's badge reads.
    badge: Option<&'a str>,
    /// Every node's outline.
    shape: NodeShape,
}

impl NodeContent for Content<'_> {
    type Node = ();
    type Id = u32;

    fn inputs(&mut self, _id: u32, _node: &()) -> Vec<InputSpec> {
        vec![InputSpec {
            id: InputId(0),
            label: "in".to_owned(),
            note: None,
            look: PinLook {
                color: Color32::GRAY,
                dots: 0,
                shape: PinShape::Circle,
            },
            policy: ConnectionPolicy::Single,
        }]
    }

    fn outputs(&mut self, _id: u32, _node: &()) -> Vec<OutputSpec> {
        vec![OutputSpec {
            id: OutputId(0),
            label: "out".to_owned(),
            look: PinLook {
                color: Color32::GRAY,
                dots: 0,
                shape: PinShape::Circle,
            },
        }]
    }

    fn title(&mut self, _id: u32, _node: &()) -> String {
        "Node".to_owned()
    }

    fn body(&mut self, ui: &mut egui::Ui, _id: u32, _node: &()) {
        ui.add(egui::DragValue::new(self.value))
            .on_hover_text("Value");
    }

    fn may_connect(&mut self, _from: OutPin<u32>, _to: InPin<u32>) -> bool {
        self.wires_allowed
    }

    fn wire_badge(&mut self, _wire: &Wire<u32>) -> Option<&str> {
        self.badge
    }

    fn shape(&mut self, _id: u32, _node: &()) -> NodeShape {
        self.shape
    }

    fn pins_onto_wire(
        &mut self,
        id: u32,
        node: &(),
        _wire: &Wire<u32>,
    ) -> Option<(InputId, OutputId)> {
        if self.insertions_allowed {
            self.chain_pins(id, node)
        } else {
            None
        }
    }
}

struct App {
    graph: Graph<(), u32>,
    canvas: Canvas<u32>,
    events: Vec<CanvasEvent<u32>>,
    /// What the nodes' bodies edit.
    value: f32,
    /// Moves the nodes only once a drag is `Finished`, as an application
    /// recording one change per drag does.
    only_finished_moves: bool,
    /// What `Content::may_connect` answers.
    wires_allowed: bool,
    /// Whether a node goes into any wire it is dragged over.
    insertions_allowed: bool,
    /// What every wire's badge reads.
    badge: Option<&'static str>,
    /// What `Content::shape` answers.
    shape: NodeShape,
}

const LEFT: u32 = 0;
const RIGHT: u32 = 1;
/// Below the other two, out of the way of the wire between them.
const BELOW: u32 = 2;

fn out_pin(node: u32) -> OutPin<u32> {
    OutPin {
        node,
        output: OutputId(0),
    }
}

fn in_pin(node: u32) -> InPin<u32> {
    InPin {
        node,
        input: InputId(0),
    }
}

fn wire(from: u32, to: u32) -> Wire<u32> {
    Wire {
        from: out_pin(from),
        to: in_pin(to),
    }
}

/// Two unconnected nodes side by side, drawn once so the layout exists.
fn harness() -> Harness<'static, App> {
    harness_with(
        &[
            (LEFT, Pos2::new(-250.0, -50.0)),
            (RIGHT, Pos2::new(100.0, -50.0)),
        ],
        &[],
    )
}

/// `LEFT` wired into `RIGHT`, and `BELOW` free under the wire.
fn harness_with_wire() -> Harness<'static, App> {
    harness_with(
        &[
            (LEFT, Pos2::new(-350.0, -150.0)),
            (RIGHT, Pos2::new(150.0, -150.0)),
            (BELOW, Pos2::new(-100.0, 100.0)),
        ],
        &[wire(LEFT, RIGHT)],
    )
}

fn harness_with(nodes: &[(u32, Pos2)], wires: &[Wire<u32>]) -> Harness<'static, App> {
    let mut graph = Graph::new();
    for (id, pos) in nodes {
        graph.add_node(*id, (), *pos).unwrap();
    }
    for wire in wires {
        graph.connect(*wire).unwrap();
    }
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1000.0, 700.0))
        // A double click is two clicks within a fraction of a second, and
        // each queued event is a frame.
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, app: &mut App| {
                let response = app.canvas.show(
                    ui,
                    &app.graph,
                    &mut Content {
                        value: &mut app.value,
                        wires_allowed: app.wires_allowed,
                        insertions_allowed: app.insertions_allowed,
                        badge: app.badge,
                        shape: app.shape,
                    },
                    &CanvasStyle::default(),
                );
                for event in &response.events {
                    let ongoing = matches!(
                        event,
                        CanvasEvent::NodesMoved {
                            phase: MovePhase::Ongoing,
                            ..
                        }
                    );
                    if !(ongoing && app.only_finished_moves) {
                        app.graph.apply(event);
                    }
                }
                app.events.extend(response.events);
            },
            App {
                graph,
                canvas: Canvas::new(),
                events: Vec::new(),
                value: 0.0,
                only_finished_moves: false,
                wires_allowed: true,
                insertions_allowed: true,
                badge: None,
                shape: NodeShape::HeaderBox,
            },
        );
    harness.run();
    harness
}

/// Graph space to where it is on screen.
fn on_screen(harness: &Harness<App>, graph_pos: Pos2) -> Pos2 {
    harness.state().canvas.layout().to_global * graph_pos
}

fn header(harness: &Harness<App>, node: u32) -> Pos2 {
    on_screen(
        harness,
        harness.state().canvas.layout().nodes[&node].grab_point(),
    )
}

fn output_pin(harness: &Harness<App>, node: u32) -> Pos2 {
    let layout = harness.state().canvas.layout();
    on_screen(harness, layout.output(out_pin(node)).unwrap().rect.center())
}

fn input_pin(harness: &Harness<App>, node: u32) -> Pos2 {
    let layout = harness.state().canvas.layout();
    on_screen(harness, layout.input(in_pin(node)).unwrap().rect.center())
}

/// A point on a wire, away from its `+` button.
fn on_wire(harness: &Harness<App>, wire: Wire<u32>) -> Pos2 {
    let layout = harness.state().canvas.layout();
    on_screen(
        harness,
        layout
            .wire(wire)
            .unwrap()
            .point_off_insert_button()
            .unwrap(),
    )
}

/// Empty canvas, well clear of every node and wire.
fn empty_spot(harness: &Harness<App>) -> Pos2 {
    on_screen(harness, Pos2::new(-50.0, 300.0))
}

fn send(harness: &mut Harness<App>, events: Vec<Event>) {
    for event in events {
        harness.event(event);
    }
    harness.run();
}

fn drag_with(
    harness: &mut Harness<App>,
    from: Pos2,
    to: Pos2,
    button: PointerButton,
    modifiers: Modifiers,
) {
    send(harness, testing::drag(from, to, button, modifiers));
}

fn drag(harness: &mut Harness<App>, from: Pos2, to: Pos2) {
    drag_with(harness, from, to, PointerButton::Primary, Modifiers::NONE);
}

fn click_at(harness: &mut Harness<App>, pos: Pos2, button: PointerButton, modifiers: Modifiers) {
    send(harness, testing::click(pos, button, modifiers));
}

fn selected_nodes(harness: &Harness<App>) -> Vec<u32> {
    harness
        .state()
        .canvas
        .selection()
        .nodes
        .iter()
        .copied()
        .collect()
}

fn emitted(harness: &Harness<App>, predicate: impl Fn(&CanvasEvent<u32>) -> bool) -> bool {
    harness.state().events.iter().any(predicate)
}

#[test]
fn dragging_from_an_output_to_an_input_connects_them() {
    let mut harness = harness();
    let (output, input) = (output_pin(&harness, LEFT), input_pin(&harness, RIGHT));

    drag(&mut harness, output, input);

    assert_eq!(harness.state().graph.wires(), &[wire(LEFT, RIGHT)]);
}

/// The application refuses the pair: the input is no drop target, and the
/// release connects nothing.
#[test]
fn a_wire_the_application_refuses_is_not_connected() {
    let mut harness = harness();
    harness.state_mut().wires_allowed = false;
    let (output, input) = (output_pin(&harness, LEFT), input_pin(&harness, RIGHT));

    drag(&mut harness, output, input);

    assert!(harness.state().graph.wires().is_empty());
    assert!(!emitted(&harness, |event| matches!(
        event,
        CanvasEvent::ConnectRequested { .. }
    )));
}

/// A wire's badge is a button, named by its text, which selects the wire.
#[test]
fn clicking_a_wire_s_badge_selects_the_wire() {
    let mut harness = harness_with_wire();
    harness.state_mut().badge = Some("round");
    // Drawn, then clickable from the frame after: what egui hit-tests.
    harness.run();
    harness.step();
    assert!(harness.state().canvas.layout().wires[0].badge.is_some());

    harness.get_by_label("round").click_accesskit();
    harness.run();

    let selection = harness.state().canvas.selection();
    assert!(selection.nodes.is_empty());
    assert!(selection.contains_wire(wire(LEFT, RIGHT)));
}

#[test]
fn dragging_a_node_by_its_header_moves_it_by_the_drag() {
    let mut harness = harness();
    let start = harness.state().graph.node(RIGHT).unwrap().pos;
    let delta = Vec2::new(60.0, 40.0);

    let grab = header(&harness, RIGHT);
    drag(&mut harness, grab, grab + delta);

    let zoom = harness.state().canvas.view.zoom;
    let moved = harness.state().graph.node(RIGHT).unwrap().pos - start;
    assert!((moved - delta / zoom).length() < 0.5, "moved by {moved:?}");
    assert!(emitted(&harness, |event| matches!(
        event,
        CanvasEvent::NodesMoved {
            phase: MovePhase::Finished,
            ..
        }
    )));
}

/// An application may write a drag only when it ends: the node still ends up
/// where it was dropped, and the canvas reports a move only when the pointer
/// moved - not every frame the graph lags behind.
#[test]
fn a_drag_applied_only_on_release_moves_the_node_and_reports_real_moves_only() {
    let mut harness = harness();
    harness.state_mut().only_finished_moves = true;
    let start = harness.state().graph.node(RIGHT).unwrap().pos;
    let grab = header(&harness, RIGHT);
    let to = grab + Vec2::new(60.0, 40.0);

    let mut events = vec![
        Event::PointerMoved(grab),
        Event::PointerButton {
            pos: grab,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        },
        Event::PointerMoved(grab.lerp(to, 0.5)),
        Event::PointerMoved(to),
    ];
    // Held still for a few frames.
    events.extend([
        Event::PointerMoved(to),
        Event::PointerMoved(to),
        Event::PointerMoved(to),
    ]);
    events.push(Event::PointerButton {
        pos: to,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    send(&mut harness, events);

    let ongoing = harness
        .state()
        .events
        .iter()
        .filter(|event| {
            matches!(
                event,
                CanvasEvent::NodesMoved {
                    phase: MovePhase::Ongoing,
                    ..
                }
            )
        })
        .count();
    assert!(
        ongoing <= 2,
        "{ongoing} moves reported for two pointer moves"
    );
    assert_ne!(harness.state().graph.node(RIGHT).unwrap().pos, start);
}

#[test]
fn dragging_a_selection_moves_every_node_in_it_alike() {
    let mut harness = harness();
    harness
        .state_mut()
        .canvas
        .set_selection(Selection::of_nodes([LEFT, RIGHT]));
    let left_start = harness.state().graph.node(LEFT).unwrap().pos;
    let right_start = harness.state().graph.node(RIGHT).unwrap().pos;

    let grab = header(&harness, RIGHT);
    drag(&mut harness, grab, grab + Vec2::new(30.0, 80.0));

    let left_moved = harness.state().graph.node(LEFT).unwrap().pos - left_start;
    let right_moved = harness.state().graph.node(RIGHT).unwrap().pos - right_start;
    assert_ne!(left_moved, Vec2::ZERO);
    assert_eq!(left_moved, right_moved);
}

/// `RIGHT` is dragged to a few pixels off `LEFT`'s top edge: it lands on
/// it, unless Shift is held.
#[test]
fn a_dragged_node_snaps_to_its_neighbour_unless_shift_is_held() {
    for (modifiers, snaps) in [(Modifiers::NONE, true), (Modifiers::SHIFT, false)] {
        let mut harness = harness_with(
            &[
                (LEFT, Pos2::new(-250.0, -50.0)),
                (RIGHT, Pos2::new(100.0, 0.0)),
            ],
            &[],
        );
        let zoom = harness.state().canvas.view.zoom;
        let grab = header(&harness, RIGHT);
        // 47 of the 50 graph units between the two tops.
        drag_with(
            &mut harness,
            grab,
            grab - Vec2::new(0.0, 47.0 * zoom),
            PointerButton::Primary,
            modifiers,
        );

        let top = harness.state().graph.node(RIGHT).unwrap().pos.y;
        let aligned = (top - -50.0).abs() < 0.5;
        assert_eq!(aligned, snaps, "with {modifiers:?} the top is at {top}");
    }
}

#[test]
fn a_box_selects_what_it_covers_and_shift_adds_to_the_selection() {
    let mut harness = harness();
    let layout = harness.state().canvas.layout();
    let left = layout.nodes[&LEFT].rect;
    let right = layout.nodes[&RIGHT].rect;
    let around_left = (
        on_screen(&harness, left.min - Vec2::splat(20.0)),
        on_screen(&harness, left.max + Vec2::splat(20.0)),
    );
    let around_right = (
        on_screen(&harness, right.min - Vec2::splat(20.0)),
        on_screen(&harness, right.max + Vec2::splat(20.0)),
    );

    drag(&mut harness, around_left.0, around_left.1);
    assert_eq!(selected_nodes(&harness), [LEFT]);

    drag_with(
        &mut harness,
        around_right.0,
        around_right.1,
        PointerButton::Primary,
        Modifiers::SHIFT,
    );
    assert_eq!(selected_nodes(&harness), [LEFT, RIGHT]);
}

/// The stroke crosses the wire between the nodes, and no node.
#[test]
fn a_command_drag_cuts_the_wires_it_crosses() {
    let mut harness = harness_with_wire();
    let crossing = on_wire(&harness, wire(LEFT, RIGHT));

    drag_with(
        &mut harness,
        crossing - Vec2::new(0.0, 40.0),
        crossing + Vec2::new(0.0, 40.0),
        PointerButton::Primary,
        Modifiers::COMMAND,
    );

    assert!(harness.state().graph.wires().is_empty());
    assert_eq!(harness.state().graph.nodes().count(), 3);
}

#[test]
fn a_node_dropped_on_a_wire_is_inserted_into_it_unless_alt_is_held() {
    for (modifiers, inserts) in [(Modifiers::NONE, true), (Modifiers::ALT, false)] {
        let mut harness = harness_with_wire();
        let grab = header(&harness, BELOW);
        let target = on_wire(&harness, wire(LEFT, RIGHT));

        drag_with(
            &mut harness,
            grab,
            target,
            PointerButton::Primary,
            modifiers,
        );

        let inserted = emitted(&harness, |event| {
            matches!(event, CanvasEvent::NodeDroppedOnWire { node: BELOW, .. })
        });
        assert_eq!(inserted, inserts, "with {modifiers:?}");
    }
}

/// The application refuses the node on that wire: releasing inserts nothing.
#[test]
fn a_node_the_application_refuses_on_a_wire_is_not_inserted() {
    let mut harness = harness_with_wire();
    harness.state_mut().insertions_allowed = false;
    let grab = header(&harness, BELOW);
    let target = on_wire(&harness, wire(LEFT, RIGHT));

    drag(&mut harness, grab, target);

    assert!(!emitted(&harness, |event| matches!(
        event,
        CanvasEvent::NodeDroppedOnWire { .. }
    )));
}

/// Which node would take the wire's place is ambiguous with several.
#[test]
fn several_nodes_dropped_on_a_wire_are_not_inserted() {
    let mut harness = harness_with(
        &[
            (LEFT, Pos2::new(-350.0, -150.0)),
            (RIGHT, Pos2::new(150.0, -150.0)),
            (BELOW, Pos2::new(-100.0, 100.0)),
            (3, Pos2::new(-100.0, 250.0)),
        ],
        &[wire(LEFT, RIGHT)],
    );
    harness
        .state_mut()
        .canvas
        .set_selection(Selection::of_nodes([BELOW, 3]));
    let grab = header(&harness, BELOW);
    let target = on_wire(&harness, wire(LEFT, RIGHT));

    drag(&mut harness, grab, target);

    assert!(!emitted(&harness, |event| matches!(
        event,
        CanvasEvent::NodeDroppedOnWire { .. }
    )));
}

#[test]
fn a_wire_released_on_empty_canvas_asks_for_a_node() {
    let mut harness = harness();
    let from = output_pin(&harness, LEFT);
    let to = empty_spot(&harness);

    drag(&mut harness, from, to);

    assert!(emitted(&harness, |event| matches!(
        event,
        CanvasEvent::WireDropped {
            from: AnyPin::Out(pin),
            ..
        } if *pin == out_pin(LEFT)
    )));
}

/// An output onto another output, and a node onto itself.
#[test]
fn a_wire_released_on_a_pin_it_cannot_connect_to_does_nothing() {
    let mut harness = harness();
    let from = output_pin(&harness, LEFT);
    let other_output = output_pin(&harness, RIGHT);
    let own_input = input_pin(&harness, LEFT);

    drag(&mut harness, from, other_output);
    drag(&mut harness, from, own_input);

    assert!(harness.state().graph.wires().is_empty());
    assert!(!emitted(&harness, |event| matches!(
        event,
        CanvasEvent::WireDropped { .. } | CanvasEvent::ConnectRequested { .. }
    )));
}

/// Wherever the pointer is, but not with a modifier held.
#[test]
fn delete_removes_the_selection_with_the_pointer_off_the_canvas() {
    let mut harness = harness();
    harness
        .state_mut()
        .canvas
        .set_selection(Selection::of_nodes([LEFT]));
    harness.remove_cursor();

    harness.key_press_modifiers(Modifiers::SHIFT, Key::Delete);
    harness.run();
    assert!(harness.state().graph.contains(LEFT));

    harness.key_press(Key::Delete);
    harness.run();
    assert!(!harness.state().graph.contains(LEFT));
}

#[test]
fn delete_removes_the_node_just_clicked_with_the_pointer_still_on_it() {
    let mut harness = harness();
    let on_node = header(&harness, LEFT);
    click_at(
        &mut harness,
        on_node,
        PointerButton::Primary,
        Modifiers::NONE,
    );
    assert_eq!(selected_nodes(&harness), [LEFT]);

    harness.key_press(Key::Delete);
    harness.run();
    assert!(!harness.state().graph.contains(LEFT));
}

#[test]
fn a_right_click_removes_a_wire_or_asks_for_the_menu_on_empty_canvas() {
    let mut harness = harness_with_wire();
    let on_the_wire = on_wire(&harness, wire(LEFT, RIGHT));
    click_at(
        &mut harness,
        on_the_wire,
        PointerButton::Secondary,
        Modifiers::NONE,
    );
    assert!(harness.state().graph.wires().is_empty());

    let empty = empty_spot(&harness);
    click_at(
        &mut harness,
        empty,
        PointerButton::Secondary,
        Modifiers::NONE,
    );
    assert!(emitted(&harness, |event| matches!(
        event,
        CanvasEvent::ContextMenuRequested { .. }
    )));
}

#[test]
fn a_right_click_on_a_pin_asks_for_its_menu() {
    let mut harness = harness();
    let pin = input_pin(&harness, RIGHT);
    click_at(&mut harness, pin, PointerButton::Secondary, Modifiers::NONE);
    assert!(emitted(&harness, |event| matches!(
        event,
        CanvasEvent::PinContextMenuRequested { pin: AnyPin::In(pin) } if *pin == in_pin(RIGHT)
    )));
    assert!(!emitted(&harness, |event| matches!(
        event,
        CanvasEvent::ContextMenuRequested { .. }
    )));
}

#[test]
fn a_right_click_on_a_node_asks_for_its_menu() {
    let mut harness = harness();
    let header = header(&harness, LEFT);
    click_at(
        &mut harness,
        header,
        PointerButton::Secondary,
        Modifiers::NONE,
    );
    assert!(emitted(&harness, |event| matches!(
        event,
        CanvasEvent::NodeContextMenuRequested { node: LEFT }
    )));
    assert!(!emitted(&harness, |event| matches!(
        event,
        CanvasEvent::ContextMenuRequested { .. }
    )));
}

#[test]
fn double_clicking_a_node_tells_the_application() {
    let mut harness = harness();
    let header = header(&harness, LEFT);
    send(&mut harness, testing::double_click(header));
    assert!(emitted(&harness, |event| matches!(
        event,
        CanvasEvent::NodeDoubleClicked { node: LEFT }
    )));
}

#[test]
fn double_clicking_a_wire_asks_for_a_node_to_insert() {
    let mut harness = harness_with_wire();
    let on_the_wire = on_wire(&harness, wire(LEFT, RIGHT));
    send(&mut harness, testing::double_click(on_the_wire));

    assert!(emitted(&harness, |event| matches!(
        event,
        CanvasEvent::WireInsertRequested { wire: inserted, .. } if *inserted == wire(LEFT, RIGHT)
    )));
}

#[test]
fn a_middle_drag_pans_the_view() {
    let mut harness = harness();
    let before = harness.state().canvas.view.center;
    let from = empty_spot(&harness);

    drag_with(
        &mut harness,
        from,
        from + Vec2::new(100.0, 50.0),
        PointerButton::Middle,
        Modifiers::NONE,
    );

    let zoom = harness.state().canvas.view.zoom;
    let panned = harness.state().canvas.view.center - before;
    assert!(
        (panned + Vec2::new(100.0, 50.0) / zoom).length() < 1.0,
        "panned by {panned:?}"
    );
}

/// A pinch, as Ctrl + wheel is: the zoom changes and the graph point under
/// the pointer stays put.
#[test]
fn zooming_keeps_the_point_under_the_pointer() {
    let mut harness = harness();
    let pointer = header(&harness, RIGHT);
    let under_pointer = harness.state().canvas.layout().to_global.inverse() * pointer;
    let zoom_before = harness.state().canvas.view.zoom;

    harness.hover_at(pointer);
    harness.event(Event::Zoom(1.5));
    harness.run();

    assert!(harness.state().canvas.view.zoom > zoom_before);
    let still_under_pointer = harness.state().canvas.layout().to_global.inverse() * pointer;
    assert!(still_under_pointer.distance(under_pointer) < 0.5);
}

/// A widget in a node's body takes the drag; the node stays where it is.
#[test]
fn a_widget_inside_a_node_wins_over_dragging_the_node() {
    let mut harness = harness();
    let start = harness.state().graph.node(LEFT).unwrap().pos;
    let node = harness.state().canvas.layout().nodes[&LEFT].rect;
    // AccessKit reports a widget on the canvas's transformed layer in that
    // layer's own space, which is graph space.
    let widget = harness
        .query_all_by_role(Role::SpinButton)
        .map(|widget| widget.rect().center())
        .find(|center| node.contains(*center))
        .expect("the node's body has its widget");
    let widget = on_screen(&harness, widget);

    drag(&mut harness, widget, widget + Vec2::new(40.0, 0.0));

    assert_ne!(harness.state().value, 0.0);
    assert_eq!(harness.state().graph.node(LEFT).unwrap().pos, start);
}

/// A pointed pill's pin is at its tip, and the corner beside the tip,
/// inside its rect but outside its outline, picks nothing.
#[test]
fn a_pointed_pill_s_pin_is_at_its_tip_and_its_corner_picks_nothing() {
    let mut harness = harness();
    harness.state_mut().shape = NodeShape::PointedPill { tip: Tip::Right };
    harness.run();
    let layout = harness.state().canvas.layout().clone();
    let node = &layout.nodes[&LEFT];
    let pin = node.outputs[0].rect.center();
    assert!((pin.x - node.rect.right()).abs() < 0.5, "at the tip's x");
    assert!((pin.y - node.rect.center().y).abs() < 0.5, "at the tip's y");
    let corner = node.rect.right_top() + egui::vec2(-0.5, 0.5);
    assert_eq!(layout.node_at(corner), None);
    assert_eq!(layout.node_at(node.rect.center()), Some(LEFT));
}

/// A press in the corner beside a pointed pill's tip, inside its bounding
/// rect, neither selects nor moves it.
#[test]
fn a_press_beside_a_pointed_pill_s_tip_picks_nothing() {
    let mut harness = harness();
    harness.state_mut().shape = NodeShape::PointedPill { tip: Tip::Right };
    harness.run();
    let start = harness.state().graph.node(LEFT).unwrap().pos;
    let rect = harness.state().canvas.layout().nodes[&LEFT].rect;
    let corner = on_screen(&harness, rect.right_top() + Vec2::new(-1.0, 1.0));
    drag(&mut harness, corner, corner + Vec2::new(80.0, 40.0));
    assert_eq!(harness.state().graph.node(LEFT).unwrap().pos, start);
    assert!(selected_nodes(&harness).is_empty());
}
