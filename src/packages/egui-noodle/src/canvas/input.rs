//! Turning this frame's egui responses into gestures: where the hit areas are
//! registered, and what each press, drag and key does to the gesture in
//! progress. Every effect on the graph leaves as a `CanvasEvent`.

use super::gestures::{Gesture, Interaction, Interactors, removable};
use super::{
    Canvas, CanvasEvent, CanvasStyle, Selection, WireLayout, polyline_crosses_segment,
    segment_intersects_rect, snap,
};
use crate::{AnyPin, Graph, MovePhase, NodeContent, NodeIdentifier, Wire};
use egui::{
    Context, Event, Key, Modifiers, PointerButton, Pos2, Rect, Response, Sense, Ui,
    emath::TSTransform,
};

impl<I: NodeIdentifier> Canvas<I> {
    /// Registers this frame's hit areas from where everything was drawn last
    /// frame - in phase with egui, which hit-tests against last frame's rects
    /// too. They go on the nodes layer, scaled like it, so a widget inside a
    /// node is registered later than its frame and wins the tie, and a
    /// slider stays a slider; pins come after the frames, so they win the
    /// node's edge. Under the command modifier a frame only senses clicks:
    /// click toggles the selection, while a drag falls through to the
    /// background. See `198-Input Arbitration.md`. Frames and pins are
    /// surfaces, not controls, so none is `Sense::FOCUSABLE`: Tab never stops
    /// on them, and an app showing egui's `interact_cursor` over every
    /// control keeps the arrow there.
    pub(super) fn register_interactors<N>(
        &self,
        nodes_ui: &mut Ui,
        graph: &Graph<N, I>,
        modifiers: egui::Modifiers,
        content_scale: f32,
        style: &CanvasStyle,
    ) -> (Interactors<I>, Interactors<AnyPin<I>>) {
        let frame_sense = if modifiers.command {
            Sense::CLICK
        } else {
            Sense::CLICK | Sense::DRAG
        };
        let to_scaled = TSTransform::from_scaling(content_scale);
        // Off-screen nodes cannot be pointed at - except the ones the gesture
        // in progress hangs off, which keep their interactors so that panning
        // them off-screen mid-drag does not read as the drag ending.
        let dragged = self.gesture.nodes();
        let visible = self
            .draw_order
            .iter()
            .filter(|id| graph.contains(**id))
            .filter_map(|id| Some((*id, self.layout.nodes.get(id)?)))
            .filter(|(id, node)| !node.culled || dragged.contains(id));
        let mut frames = Vec::new();
        let mut pins = Vec::new();
        for (id, node) in visible {
            frames.push((
                id,
                nodes_ui.interact(
                    to_scaled * node.rect,
                    nodes_ui.scope_id().with(("frame", id)),
                    frame_sense,
                ),
            ));
            for (pin, rect) in node.pins(id) {
                pins.push((
                    pin,
                    nodes_ui.interact(
                        to_scaled * rect.expand(style.pin_hit_expansion),
                        nodes_ui.scope_id().with(("pin", pin)),
                        Sense::CLICK | Sense::DRAG,
                    ),
                ));
            }
        }
        (frames, pins)
    }

    /// Reads this frame's responses, updates the gesture and the selection,
    /// and reports what changed. The order of the four phases is the order the
    /// user perceives: a press on a widget wins over the same press reaching
    /// the background behind it.
    /// A click on `wire` selects it alone, or toggles it with the command
    /// modifier.
    fn click_wire(&mut self, wire: Wire<I>, modifiers: Modifiers) {
        if modifiers.command {
            self.selection.toggle_wire(wire);
        } else {
            self.selection = Selection::of_wire(wire);
        }
    }

    pub(super) fn handle_input<N, C: NodeContent<Node = N, Id = I>>(
        &mut self,
        graph: &Graph<N, I>,
        content: &mut C,
        interaction: Interaction<'_, I>,
        style: &CanvasStyle,
        events: &mut Vec<CanvasEvent<I>>,
    ) {
        let selection_before = self.selection.clone();
        self.selection.retain_shown(graph, content);
        self.press_on_widget(graph, content, interaction, events);
        self.advance_gesture(graph, content, interaction, style, events);
        self.press_on_background(graph, interaction, events);
        self.delete_key(graph, content, &interaction.background.ctx, events);
        if self.selection != selection_before {
            events.push(CanvasEvent::SelectionChanged {
                selection: self.selection.clone(),
            });
        }
    }

    /// A press on a node's frame or on a pin: what it selects, what it raises,
    /// and the gesture it begins, or the menu it asks for. The `+` on a wire
    /// is here too - it is a click on a widget, even though it begins
    /// nothing.
    fn press_on_widget<N, C: NodeContent<Id = I>>(
        &mut self,
        graph: &Graph<N, I>,
        content: &mut C,
        interaction: Interaction<'_, I>,
        events: &mut Vec<CanvasEvent<I>>,
    ) {
        let Interaction {
            frames,
            pins,
            badges,
            insert_button,
            pointer,
            press_origin,
            modifiers,
            ..
        } = interaction;

        // A press inside a node's bounding rect but outside its outline - the
        // corner beside a pill's tip - picks nothing.
        let outside_outline: Vec<I> = (frames.iter())
            .map(|(id, _)| *id)
            .filter(|id| {
                press_origin
                    .or(pointer)
                    .zip(self.layout.nodes.get(id))
                    .is_some_and(|(at, node)| !node.shape.contains(node.rect, at))
            })
            .collect();
        for (id, response) in frames {
            if outside_outline.contains(id) {
                continue;
            }
            if response.clicked() {
                if modifiers.command {
                    self.selection.toggle_node(*id);
                } else {
                    self.select_only(*id);
                }
                self.raise(*id);
            }
            if response.double_clicked() {
                events.push(CanvasEvent::NodeDoubleClicked { node: *id });
            }
            if response.secondary_clicked() {
                events.push(CanvasEvent::NodeContextMenuRequested { node: *id });
            }
            if response.drag_started_by(PointerButton::Primary) {
                if !self.selection.contains_node(*id) {
                    self.select_only(*id);
                }
                self.raise(*id);
                if let Some(grabbed) = press_origin.or(pointer) {
                    self.gesture = self.begin_node_drag(graph, *id, grabbed);
                }
            }
        }

        for (pin, response) in pins {
            if response.drag_started_by(PointerButton::Primary)
                && let Some(pointer) = pointer
            {
                self.gesture = Gesture::DraggingWire {
                    origin: *pin,
                    current: pointer,
                    drop_targets: self.drop_targets(*pin, content),
                };
            }
            if response.secondary_clicked() {
                events.push(CanvasEvent::PinContextMenuRequested { pin: *pin });
            }
        }

        for (wire, response) in badges {
            if response.clicked() {
                self.click_wire(*wire, modifiers);
            }
        }

        if let Some((rect, response)) = insert_button
            && response.clicked()
            && let Some(wire) = self.hovered.wire
        {
            events.push(CanvasEvent::WireInsertRequested {
                wire,
                pos: rect.center(),
            });
        }
    }

    /// Moves the gesture in progress along with the pointer, and settles it
    /// when it ends.
    fn advance_gesture<N, C: NodeContent<Node = N, Id = I>>(
        &mut self,
        graph: &Graph<N, I>,
        content: &mut C,
        interaction: Interaction<'_, I>,
        style: &CanvasStyle,
        events: &mut Vec<CanvasEvent<I>>,
    ) {
        let Interaction {
            frames,
            pins,
            background,
            pointer,
            modifiers,
            ..
        } = interaction;

        // Taken out for the duration, so the arms can borrow the rest of `self`.
        let mut gesture = std::mem::take(&mut self.gesture);
        let ended = match &mut gesture {
            Gesture::Idle => false,
            Gesture::DraggingNodes {
                handle,
                grab,
                targets,
                reported,
                guide_x,
                guide_y,
                insert_target,
            } => {
                if let Some(pointer) = pointer {
                    for (id, offset) in grab.iter() {
                        targets.insert(*id, pointer + *offset);
                    }
                    let snapped = if modifiers.shift {
                        snap::Snap::default()
                    } else {
                        self.snap_targets(graph, targets, style)
                    };
                    for target in targets.values_mut() {
                        *target += snapped.delta;
                    }
                    *guide_x = snapped.guide_x;
                    *guide_y = snapped.guide_y;
                    // Alt is "move past this wire".
                    *insert_target = if modifiers.alt {
                        None
                    } else {
                        self.insert_target_under(
                            graph,
                            content,
                            pointer,
                            targets,
                            style,
                            *insert_target,
                        )
                    };
                }
                let ended = drag_ended(frames, handle);
                let phase = if ended {
                    MovePhase::Finished
                } else {
                    MovePhase::Ongoing
                };
                self.report_moves(graph, targets, reported, phase, *insert_target, events);
                ended
            }
            Gesture::BoxSelecting {
                start,
                current,
                preview,
            } => {
                if let Some(pointer) = pointer {
                    *current = pointer;
                }
                *preview = self
                    .layout
                    .contents_of(Rect::from_two_pos(*start, *current));
                if modifiers.shift {
                    preview.extend(&self.selection);
                }
                let ended = background.drag_stopped();
                if ended {
                    self.selection = std::mem::take(preview);
                }
                ended
            }
            Gesture::DraggingWire {
                origin,
                current,
                drop_targets,
            } => {
                if let Some(pointer) = pointer {
                    *current = pointer;
                }
                let ended = drag_ended(pins, origin);
                if ended {
                    let target = self.layout.pin_at(*current, style.pin_hit_expansion);
                    self.release_wire(*origin, target, drop_targets, *current, events);
                }
                ended
            }
            Gesture::Cutting {
                stroke,
                wires,
                nodes,
            } => {
                if let Some(pointer) = pointer {
                    self.extend_cut(stroke, wires, nodes, pointer);
                }
                let ended = background.drag_stopped();
                if ended && (!wires.is_empty() || !nodes.is_empty()) {
                    let nodes = removable(graph, content, std::mem::take(nodes));
                    events.push(self.delete_request(graph, nodes, std::mem::take(wires)));
                }
                ended
            }
        };
        self.gesture = if ended { Gesture::Idle } else { gesture };
    }

    /// A press or click that reached the canvas behind every widget: it starts
    /// a box selection or a cut stroke, picks a wire out or clears the
    /// selection, inserts into a wire, or asks for the application's menu.
    fn press_on_background<N>(
        &mut self,
        graph: &Graph<N, I>,
        interaction: Interaction<'_, I>,
        events: &mut Vec<CanvasEvent<I>>,
    ) {
        let Interaction {
            background,
            pointer,
            press_origin,
            modifiers,
            ..
        } = interaction;

        if background.drag_started_by(PointerButton::Primary)
            && let Some(pointer) = pointer
        {
            let start = press_origin.unwrap_or(pointer);
            // Under the command modifier node frames only sense clicks, so this
            // drag reaches the background even when it began over a node.
            self.gesture = if modifiers.command {
                Gesture::Cutting {
                    stroke: vec![start, pointer],
                    wires: Vec::new(),
                    nodes: Vec::new(),
                }
            } else {
                Gesture::BoxSelecting {
                    start,
                    current: pointer,
                    preview: Selection::default(),
                }
            };
        }
        if background.clicked() {
            match self.hovered.wire {
                Some(wire) => self.click_wire(wire, modifiers),
                None if !modifiers.command => self.selection.clear(),
                None => {}
            }
        }
        if background.double_clicked()
            && let Some(wire) = self.hovered.wire
            && let Some(pos) = pointer
        {
            events.push(CanvasEvent::WireInsertRequested { wire, pos });
        }
        if background.secondary_clicked()
            && let Some(pos) = pointer
        {
            match self.hovered.wire {
                Some(wire) => events.push(self.delete_request(graph, Vec::new(), vec![wire])),
                None => events.push(CanvasEvent::ContextMenuRequested { pos }),
            }
        }
    }

    /// Delete and Backspace, without a modifier, wherever the pointer is: only
    /// a text field or a modal dialog having the keyboard stops them
    /// (`191-Command Buttons and Key Bindings.md`).
    fn delete_key<N, C: NodeContent<Node = N, Id = I>>(
        &self,
        graph: &Graph<N, I>,
        content: &mut C,
        ctx: &Context,
        events: &mut Vec<CanvasEvent<I>>,
    ) {
        if self.selection.is_empty() || !keyboard_is_free(ctx) {
            return;
        }
        // Not `consume_key`, which would take Shift+Delete too: it matches
        // modifiers logically, ignoring Shift and Alt.
        let delete_pressed = ctx.input_mut(|input| {
            let mut pressed = false;
            input.events.retain(|event| {
                let is_delete = matches!(
                    event,
                    Event::Key { key: Key::Delete | Key::Backspace, pressed: true, modifiers, .. }
                        if modifiers.is_none()
                );
                pressed |= is_delete;
                !is_delete
            });
            pressed
        });
        if delete_pressed {
            let nodes = removable(graph, content, self.selection.nodes.iter().copied());
            events.push(self.delete_request(
                graph,
                nodes,
                self.selection.wires.iter().copied().collect(),
            ));
        }
    }

    /// Grows the cut stroke to the pointer and marks everything the new
    /// segment crossed. Nothing already marked is re-tested, and nothing
    /// off-screen can be cut, since it was not drawn to cross.
    fn extend_cut(
        &self,
        stroke: &mut Vec<Pos2>,
        wires: &mut Vec<Wire<I>>,
        nodes: &mut Vec<I>,
        pointer: Pos2,
    ) {
        if stroke.last() == Some(&pointer) {
            return;
        }
        stroke.push(pointer);
        // Only the newest segment can cross anything new.
        let (a, b) = (stroke[stroke.len() - 2], stroke[stroke.len() - 1]);
        for wire in wires_crossed_by(&[a, b], &self.layout.wires) {
            if !wires.contains(&wire) {
                wires.push(wire);
            }
        }
        for (id, node) in &self.layout.nodes {
            if !node.culled && !nodes.contains(id) && segment_intersects_rect(a, b, node.rect) {
                nodes.push(*id);
            }
        }
    }
}

/// Neither a text field nor a modal dialog has the keyboard: what every key
/// acting on the canvas behind them checks first.
pub fn keyboard_is_free(ctx: &Context) -> bool {
    !ctx.egui_wants_keyboard_input() && ctx.memory(|memory| memory.top_modal_layer()).is_none()
}

/// Whether the drag that started on `key`'s interactor has ended - including
/// by that interactor no longer existing.
fn drag_ended<K: PartialEq>(responses: &[(K, Response)], key: &K) -> bool {
    responses
        .iter()
        .find(|(other, _)| other == key)
        .is_none_or(|(_, response)| response.drag_stopped())
}

/// Every wire whose drawn polyline the stroke crosses.
fn wires_crossed_by<I: NodeIdentifier>(stroke: &[Pos2], wires: &[WireLayout<I>]) -> Vec<Wire<I>> {
    wires
        .iter()
        .filter(|wire| {
            stroke
                .windows(2)
                .any(|segment| polyline_crosses_segment(&wire.polyline, segment[0], segment[1]))
        })
        .map(|wire| wire.wire)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{InPin, InputId, OutPin, OutputId, SequentialNodeId as NodeId};
    use egui::{Color32, pos2};

    fn wire_layout(index: u64, polyline: Vec<Pos2>) -> WireLayout<NodeId> {
        WireLayout {
            wire: Wire {
                from: OutPin {
                    node: NodeId(index),
                    output: OutputId(0),
                },
                to: InPin {
                    node: NodeId(index + 100),
                    input: InputId(0),
                },
            },
            from: polyline[0],
            to: polyline[polyline.len() - 1],
            polyline,
            color: Color32::WHITE,
            badge: None,
        }
    }

    #[test]
    fn a_stroke_cuts_every_wire_it_crosses_and_no_other() {
        let wires = [
            wire_layout(0, vec![pos2(0.0, 0.0), pos2(100.0, 0.0)]),
            wire_layout(1, vec![pos2(0.0, 50.0), pos2(100.0, 50.0)]),
            wire_layout(2, vec![pos2(0.0, 500.0), pos2(100.0, 500.0)]),
        ];
        // Down across the first two, bending away before the third.
        let stroke = [pos2(50.0, -10.0), pos2(50.0, 60.0), pos2(300.0, 60.0)];

        let crossed = wires_crossed_by(&stroke, &wires);

        assert_eq!(crossed, vec![wires[0].wire, wires[1].wire]);
    }

    #[test]
    fn a_single_point_is_no_stroke() {
        let wires = [wire_layout(0, vec![pos2(0.0, 0.0), pos2(100.0, 0.0)])];
        assert!(wires_crossed_by(&[pos2(50.0, 0.0)], &wires).is_empty());
    }
}
