//! A value a control can drive, whatever its family: what its address resolves to - its
//! ValueType, how it is edited, its value now, or why it can't be driven - and the commands
//! driving it, each keeping its own persistence (the document and undo for a UiNode's input and
//! the speed, this user's view for the play state). Learning, checking a mapping, routing a
//! control's moves, the badges and the Controllers window all go through it, and never tell the
//! families apart again. See `355-Controller Mappings.md`.

use crate::command::commands::graph::SetSlotValue;
use crate::command::commands::{controllers, preview};
use crate::command::{CoalesceKey, Command, CommandContext};
use crate::document::{
    ControllerMapping, Document, NodeId, PreviewValue, ValueAddress, input_id, mappable_value_type,
};
use crate::project::PreviewView;
use slots::prelude::{BoolValue, EventValue, NumberValue, Value};
use slots::{EditingSpec, Scale, SlotPath, SoftRange, ValueType};
use utils::{OptionExt, Result, internal_error, user_error};

/// What an address is resolved against: the project, and what this user's preview shows.
#[derive(Clone, Copy)]
pub struct ValueSources<'a> {
    pub document: &'a Document,
    pub preview: PreviewView,
}

/// The value at an address, as a mapping onto it reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct MappableValue {
    pub value_type: ValueType,
    /// Its soft range and scale, which a mapping learned onto it copies.
    pub editing: EditingSpec,
    /// What a continuous control learned onto it spans (`InputSlot::display_range`).
    pub display_range: SoftRange,
    pub current: Value,
}

/// The speeds a fader learned onto the preview's speed spans, logarithmically: real time in its
/// middle.
const SPEED_SPAN: (f64, f64) = (0.1, 10.0);

impl<'a> ValueSources<'a> {
    pub fn of(ctx: &'a CommandContext) -> Self {
        Self {
            document: ctx.document,
            preview: PreviewView::of(ctx.preview.clock()),
        }
    }
}

impl ValueAddress {
    /// The value it names, or why no control can drive it: a UiNode or its input gone, a wire
    /// into it, a type no single control drives.
    pub fn resolve(&self, sources: ValueSources) -> Result<MappableValue> {
        match self {
            ValueAddress::NodeInput { node, slot } => {
                let document = sources.document;
                let ui_node = &(document.node(*node))
                    .ok_or_else(|| user_error!("UiNode {node} is gone"))?
                    .payload;
                let input = input_id(slot.as_str());
                let declared = (ui_node.scene_input(input))
                    .ok_or_else(|| user_error!("its UiNode has no input '{slot}'"))?;
                if document.wired_inputs(*node).contains(&input) {
                    return Err(user_error!("a wire feeds input '{slot}'")
                        .fix("remove the wire for a controller to drive the value"));
                }
                let value_type = mappable_value_type(ui_node, declared)?;
                let (current, _) = (ui_node.unwired_value(&SlotPath::of_slot(slot.clone())))
                    .ok_or_else(|| user_error!("input '{slot}' holds no value to drive"))?;
                let dimension = ui_node.dimension();
                Ok(MappableValue {
                    value_type,
                    editing: declared.fields(dimension).editing_spec.clone(),
                    display_range: declared.display_range(dimension),
                    current: current.into_owned(),
                })
            }
            ValueAddress::Preview(PreviewValue::Speed) => {
                let (min, max) = SPEED_SPAN;
                let editing = EditingSpec {
                    scale: Scale::Logarithmic {
                        drag_log_speed: None,
                    },
                    ..EditingSpec::of_soft_range(min, max)
                };
                Ok(MappableValue {
                    value_type: ValueType::Number,
                    display_range: editing.display_range(None, ValueType::Number),
                    editing,
                    current: Value::Number(NumberValue(sources.document.playback_speed().get())),
                })
            }
            ValueAddress::Preview(PreviewValue::Playing) => Ok(MappableValue {
                value_type: ValueType::Bool,
                editing: EditingSpec::default(),
                display_range: SoftRange::default(),
                current: Value::Bool(BoolValue(sources.preview.playback.playing)),
            }),
            ValueAddress::Preview(PreviewValue::ResetTime) => Ok(MappableValue {
                value_type: ValueType::Event,
                editing: EditingSpec::default(),
                display_range: SoftRange::default(),
                current: Value::Event(EventValue::default()),
            }),
        }
    }

    /// What a control's move sends to set it to `value`: its moves merged into one undo entry
    /// until it rests.
    pub fn drive(&self, value: Value) -> Box<dyn Command> {
        Box::new(controllers::DriveValue {
            target: self.clone(),
            value,
        })
    }

    /// What a press triggering it sends: an Event of a UiNode's for the preview's next step, or
    /// the preview's time reset.
    pub fn trigger(&self) -> Result<Box<dyn Command>> {
        match self {
            ValueAddress::NodeInput { node, slot } => Ok(Box::new(preview::TriggerEvent {
                node: *node,
                slot: slot.clone(),
            })),
            ValueAddress::Preview(PreviewValue::ResetTime) => Ok(Box::new(preview::ResetTime)),
            ValueAddress::Preview(value @ (PreviewValue::Speed | PreviewValue::Playing)) => Err(
                internal_error!("triggering the preview's {value:?}, which is no Event"),
            ),
        }
    }

    /// The command setting it to `value`, as its widget would: `graph.set_slot_value`,
    /// `preview.set_speed`, `preview.play` or `preview.pause`.
    pub(crate) fn setter(&self, value: Value) -> Result<Box<dyn Command>> {
        match (self, value) {
            (ValueAddress::NodeInput { node, slot }, value) => Ok(Box::new(SetSlotValue {
                node: *node,
                slot: slot.clone(),
                value: Some(value),
            })),
            (ValueAddress::Preview(PreviewValue::Speed), value) => {
                let speed = value.scalar().with_internal_context(|| {
                    format!(
                        "setting the preview's speed to a {}",
                        value.value_type().label()
                    )
                })?;
                Ok(Box::new(preview::SetSpeed { speed }))
            }
            (ValueAddress::Preview(PreviewValue::Playing), Value::Bool(BoolValue(true))) => {
                Ok(Box::new(preview::Play))
            }
            (ValueAddress::Preview(PreviewValue::Playing), Value::Bool(BoolValue(false))) => {
                Ok(Box::new(preview::Pause))
            }
            (ValueAddress::Preview(PreviewValue::Playing), value) => Err(internal_error!(
                "setting whether the preview plays to a {}",
                value.value_type().label()
            )),
            (ValueAddress::Preview(PreviewValue::ResetTime), _) => Err(internal_error!(
                "setting the preview's time reset, an Event, to a value"
            )),
        }
    }

    /// What successive settings of it merge into one undo entry by: `None` for what undo doesn't
    /// record.
    pub(crate) fn coalesce_key(&self) -> Option<CoalesceKey> {
        match self {
            ValueAddress::NodeInput { node, slot } => Some(CoalesceKey::SlotValue {
                node: *node,
                slot: slot.clone(),
            }),
            ValueAddress::Preview(PreviewValue::Speed) => Some(CoalesceKey::PlaybackSpeed),
            ValueAddress::Preview(PreviewValue::Playing | PreviewValue::ResetTime) => None,
        }
    }

    /// The UiNode it is an input of, if it is one.
    pub fn node(&self) -> Option<NodeId> {
        match self {
            ValueAddress::NodeInput { node, .. } => Some(*node),
            ValueAddress::Preview(_) => None,
        }
    }

    /// "Blur - radius", "Preview speed": what the user knows it by, a UiNode's gone included.
    pub fn label(&self, document: &Document) -> String {
        match self {
            ValueAddress::NodeInput { node, slot } => {
                let Some(ui_node) = document.node(*node) else {
                    return format!("a deleted node - {slot}");
                };
                let input = (ui_node.payload.scene_input(input_id(slot.as_str())))
                    .map(|input| input.label(ui_node.payload.dimension()).into_owned())
                    .unwrap_or_else(|| slot.to_string());
                format!("{} - {input}", document.label_of(*node))
            }
            ValueAddress::Preview(PreviewValue::Speed) => "Preview speed".to_owned(),
            ValueAddress::Preview(PreviewValue::Playing) => "Preview play / pause".to_owned(),
            ValueAddress::Preview(PreviewValue::ResetTime) => "Preview reset time".to_owned(),
        }
    }
}

impl ControllerMapping {
    /// The value it drives, or why it drives nothing: its target gone or no longer one a control
    /// drives (a UiNode deleted, its input wired or its type changed), an action that suits it no
    /// longer (a project edited by hand). Kept, so editing back brings it back.
    pub fn verify(&self, sources: ValueSources) -> Result<MappableValue> {
        let value =
            (self.target.resolve(sources)).map_err(|error| error.fix("remove the mapping"))?;
        self.mapping.verify_drives(value.value_type)?;
        self.mapping.verify_action(&self.mapping.action)?;
        Ok(value)
    }
}
