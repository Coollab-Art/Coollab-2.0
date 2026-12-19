//! What a [`ValueAddress`] names, for a control mapped onto it, and the command driving it, so
//! nothing else tells its families apart (`355-Controller Mappings.md`).

use crate::command::commands::controllers::DriveValue;
use crate::command::commands::preview;
use crate::command::{CoalesceKey, Command};
use crate::document::{
    ControllerMapping, Document, HolderId, NodeId, PreviewEvent, PreviewValue, ValueAddress,
    input_id, mappable_value_type,
};
use crate::preview::{PLAYBACK_SPEED_DOMAIN, playback_speed_spec};
use crate::project::PreviewView;
use control::MappableValue;
use egui_noodle::InPin;
use runtime::LiveClock;
use slots::prelude::{BoolValue, EventValue, NumberValue, Value};
use slots::{EditingSpec, SlotPath, SoftRange, ValueType};
use utils::{Result, internal_error, user_error};

/// What an address is resolved against: the project, and what this user's preview shows.
#[derive(Clone, Copy)]
pub struct ValueSources<'a> {
    pub document: &'a Document,
    pub preview: PreviewView,
}

impl<'a> ValueSources<'a> {
    /// `document`, and what the preview playing on `clock` shows now.
    pub fn of(document: &'a Document, clock: &LiveClock) -> Self {
        Self {
            document,
            preview: PreviewView::of(clock),
        }
    }
}

impl ValueAddress {
    /// The value it names, or why no control can drive it: what holds its input or the input
    /// gone, a wire into it, a type no single control drives.
    pub fn resolve(&self, sources: ValueSources) -> Result<MappableValue> {
        match self {
            ValueAddress::Input { holder, slot } => {
                let document = sources.document;
                if document.is_input_default(*holder, slot) {
                    return Err(user_error!(
                        "input '{slot}' is the default of an input of its scene, which only placing the scene reads"
                    )
                    .fix("map the input of the node or the clip placing the scene")
                    .fix("for a value a control drives inside the scene, use a Value node"));
                }
                let (values, declared) = document.node_input(*holder, slot)?;
                let wired = (holder.node()).is_some_and(|node| {
                    document.shows_wire_into(InPin {
                        node,
                        input: input_id(slot.as_str()),
                    })
                });
                if wired {
                    return Err(user_error!("a wire feeds input '{slot}'")
                        .fix("remove the wire for a controller to drive the value"));
                }
                let value_type = mappable_value_type(values.derived(), declared)?;
                let (current, _) = (values.unwired_value(&SlotPath::of_slot(slot.clone())))
                    .ok_or_else(|| user_error!("input '{slot}' holds no value to drive"))?;
                let dimension = values.derived().dimension();
                Ok(MappableValue {
                    value_type,
                    editing: declared.fields(dimension).editing_spec.clone(),
                    display_range: declared.display_range(dimension),
                    current: current.into_owned(),
                })
            }
            ValueAddress::Preview(PreviewValue::Speed) => {
                let editing = playback_speed_spec();
                Ok(MappableValue {
                    value_type: ValueType::Number,
                    display_range: editing
                        .display_range(Some(&PLAYBACK_SPEED_DOMAIN), ValueType::Number),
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
            ValueAddress::PreviewEvent(PreviewEvent::ResetTime) => Ok(MappableValue {
                value_type: ValueType::Event,
                editing: EditingSpec::default(),
                display_range: SoftRange::default(),
                current: Value::Event(EventValue::default()),
            }),
        }
    }

    /// What a control's move sends to set it to `value`, an Event triggering it: a value undo
    /// records driven as one entry until the control rests, whether the preview plays set by
    /// `preview.play` or `preview.pause`, an Event triggered by `preview.trigger_event` or
    /// `preview.reset_time`.
    pub fn drive_command(&self, value: Value) -> Result<Box<dyn Command>> {
        Ok(match (self, value) {
            (ValueAddress::Input { holder, slot }, Value::Event(_)) => {
                Box::new(preview::TriggerEvent {
                    holder: *holder,
                    slot: slot.clone(),
                })
            }
            (ValueAddress::Input { .. } | ValueAddress::Preview(PreviewValue::Speed), value) => {
                Box::new(DriveValue {
                    target: self.clone(),
                    value,
                })
            }
            (ValueAddress::Preview(PreviewValue::Playing), Value::Bool(BoolValue(true))) => {
                Box::new(preview::Play)
            }
            (ValueAddress::Preview(PreviewValue::Playing), Value::Bool(BoolValue(false))) => {
                Box::new(preview::Pause)
            }
            (ValueAddress::Preview(PreviewValue::Playing), value) => {
                return Err(internal_error!(
                    "setting whether the preview plays to a {}",
                    value.value_type().label()
                ));
            }
            (ValueAddress::PreviewEvent(PreviewEvent::ResetTime), _) => {
                Box::new(preview::ResetTime)
            }
        })
    }

    /// What successive settings of it merge into one undo entry by: `None` for what undo doesn't
    /// record.
    pub(crate) fn coalesce_key(&self) -> Option<CoalesceKey> {
        match self {
            ValueAddress::Input { holder, slot } => Some(CoalesceKey::slot_value(*holder, slot)),
            ValueAddress::Preview(PreviewValue::Speed) => Some(CoalesceKey::PlaybackSpeed),
            ValueAddress::Preview(PreviewValue::Playing) | ValueAddress::PreviewEvent(_) => None,
        }
    }

    /// The UiNode or the placement it is an input of, if it is one.
    pub fn node(&self) -> Option<NodeId> {
        match self {
            ValueAddress::Input { holder, .. } => holder.node(),
            ValueAddress::Preview(_) | ValueAddress::PreviewEvent(_) => None,
        }
    }

    /// "Blur - radius", "Preview speed": what the user knows it by, a UiNode's gone included.
    pub fn label(&self, document: &Document) -> String {
        match self {
            ValueAddress::Input { holder, slot } => {
                let Some(pins) = document.derived(*holder) else {
                    return format!("a deleted node - {slot}");
                };
                let input = (pins.scene_input(input_id(slot.as_str())))
                    .map(|input| input.label(pins.dimension()).into_owned())
                    .unwrap_or_else(|| slot.to_string());
                let holder = match holder {
                    HolderId::Node(node) => document.label_of(*node),
                    HolderId::Layer(_) => (document.name_of(*holder)).unwrap_or_default(),
                };
                format!("{holder} - {input}")
            }
            ValueAddress::Preview(PreviewValue::Speed) => "Preview speed".to_owned(),
            ValueAddress::Preview(PreviewValue::Playing) => "Preview play / pause".to_owned(),
            ValueAddress::PreviewEvent(PreviewEvent::ResetTime) => "Preview reset time".to_owned(),
        }
    }
}

impl ControllerMapping {
    /// The value it drives, or why it drives nothing: its target gone or no longer one a control
    /// drives (a UiNode deleted, its input wired or its type changed), an action that suits it no
    /// longer (a project edited by hand). Kept, so editing back brings it back.
    pub fn verified_value(&self, sources: ValueSources) -> Result<MappableValue> {
        let value =
            (self.target.resolve(sources)).map_err(|error| error.fix("remove the mapping"))?;
        self.verify_drives(&value)?;
        Ok(value)
    }

    /// Why it can't drive `value`, its target's as [`ValueAddress::resolve`] gave it, if it
    /// can't.
    pub fn verify_drives(&self, value: &MappableValue) -> Result<()> {
        self.mapping.verify_drives(value.value_type)?;
        self.mapping.verify_action(&self.mapping.action)
    }
}
