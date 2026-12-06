//! The keys of a `KeyframeTable` a UiNode holds for one of its inputs, as the Inspector's widgets
//! read them out of its cells and edit them, through the table commands: each key a row, known by
//! its `RowId`. And what the keyframe editor and the colour ramp share.

use crate::command::commands::history::{Batch, EndEntry};
use crate::command::commands::table::{AddRow, RemoveRow, RowAt, SetCell};
use crate::command::{CoalesceKey, Command, CommandQueue};
use crate::document::TableAt;
use egui::{Rect, Ui};
use slots::prelude::glam::DVec2;
use slots::prelude::{EnumValue, NumberValue, Value, Vector2Value};
use slots::{Interpolation, KeyframeTable, SlotId};
use table::{AuthoredTable, Column, RowId, cell_text, cell_value};
use utils::{ImageSize, OptionExt, Result, ResultExt, user_error};

/// One key, read out of its row.
#[derive(Clone, Debug)]
pub(super) struct Key {
    pub id: RowId,
    pub position: f64,
    /// Its value, as a value of its ValueType holds it: a colour sRGB, straight
    /// (`ColorValue::ENCODING`), as its cell holds it within [0, 1] (`table::cell_value`).
    pub value: Value,
    pub interpolation: Interpolation,
    /// A scalar key's Bezier handles, offsets from it in (position, value); zero for another.
    pub left_handle: DVec2,
    pub right_handle: DVec2,
}

impl Key {
    /// Its value as one number: 0 for a value of several.
    pub fn scalar(&self) -> f64 {
        self.value.scalar().unwrap_or_default()
    }

    pub fn point(&self) -> DVec2 {
        DVec2::new(self.position, self.scalar())
    }
}

/// The keys of `table`, sorted by position - two at one position as the user ordered them - as
/// the code reading them packs them.
pub(super) fn read_keys(table: &AuthoredTable) -> Result<Vec<Key>> {
    let columns = table.columns_by_slot_id();
    let mut keys = (table.rows.iter())
        .map(|row| -> Result<Key> {
            let cell = |member: &str| -> Result<Option<Value>> {
                let Some(column) = columns.get(&SlotId::new(member)?) else {
                    return Ok(None);
                };
                let text = AuthoredTable::cell(row, column)?;
                cell_value(text, &column.column_type(), &[])
                    .map(Some)
                    .with_context(|| format!("in the column `{member}`"))
            };
            let required = |member: &str| -> Result<Value> {
                cell(member)?.with_internal_context(|| format!("keys of no column `{member}`"))
            };
            let handle = |member: &str| -> Result<DVec2> {
                Ok(match cell(member)? {
                    Some(Value::Vector2(Vector2Value(offset))) => offset,
                    _ => DVec2::ZERO,
                })
            };
            let interpolation = match required(KeyframeTable::INTERPOLATION)? {
                Value::Enum(option) => option.as_int().and_then(Interpolation::from_int),
                _ => None,
            };
            Ok(Key {
                id: row.id,
                position: (required(KeyframeTable::POSITION)?.scalar())
                    .internal_context("a key's position is no number")?,
                value: required(KeyframeTable::VALUE)?,
                interpolation: interpolation.ok_or_else(|| {
                    user_error!("a key's interpolation is no option")
                        .fix("pick how it goes to the next key in its menu")
                })?,
                left_handle: handle(KeyframeTable::LEFT_HANDLE)?,
                right_handle: handle(KeyframeTable::RIGHT_HANDLE)?,
            })
        })
        .collect::<Result<Vec<_>>>()
        .context("reading the keys")?;
    keys.sort_by(|a, b| a.position.total_cmp(&b.position));
    Ok(keys)
}

pub(super) fn key_of(keys: &[Key], id: RowId) -> Option<&Key> {
    keys.iter().find(|key| key.id == id)
}

/// The commands editing the keys of `table`, at `at`.
pub(super) struct KeyEdits<'a> {
    pub at: &'a TableAt,
    pub table: &'a AuthoredTable,
}

impl KeyEdits<'_> {
    pub fn set_position(&self, key: &Key, position: f64) -> Result<SetCell> {
        self.set(
            key,
            KeyframeTable::POSITION,
            &Value::Number(NumberValue(position)),
        )
    }

    pub fn set_value(&self, key: &Key, value: &Value) -> Result<SetCell> {
        self.set(key, KeyframeTable::VALUE, value)
    }

    pub fn set_interpolation(&self, key: &Key, interpolation: Interpolation) -> Result<SetCell> {
        self.set(
            key,
            KeyframeTable::INTERPOLATION,
            &interpolation_value(interpolation),
        )
    }

    pub fn set_handle(&self, key: &Key, member: &str, offset: DVec2) -> Result<SetCell> {
        self.set(key, member, &Value::Vector2(Vector2Value(offset)))
    }

    /// Ends the undo entry of the edits of `key`'s row: a drag of it released.
    pub fn end_entry(&self, key: &Key) -> EndEntry {
        EndEntry {
            key: CoalesceKey::TableRow {
                table: self.at.clone(),
                row: RowAt::Id(key.id),
            },
        }
    }

    pub fn remove(&self, key: &Key) -> RemoveRow {
        RemoveRow {
            table: self.at.clone(),
            row: RowAt::Id(key.id),
        }
    }

    /// Adds a key last, at `position`, of `value`, its segment as `interpolation` says.
    pub fn add(
        &self,
        position: f64,
        value: &Value,
        interpolation: Interpolation,
    ) -> Result<AddRow> {
        let cells = [
            (
                KeyframeTable::POSITION,
                Value::Number(NumberValue(position)),
            ),
            (KeyframeTable::VALUE, value.clone()),
            (
                KeyframeTable::INTERPOLATION,
                interpolation_value(interpolation),
            ),
        ];
        let cells = (cells.iter())
            .map(|(member, value)| Ok((SlotId::new(*member)?, self.text_of(member, value)?)))
            .collect::<Result<_>>()?;
        Ok(AddRow {
            table: Some(self.at.clone()),
            index: None,
            cells,
        })
    }

    /// Several edits as one undo entry, labelled `label`.
    pub fn batch(label: &str, commands: Vec<SetCell>) -> Batch {
        Batch {
            label: label.to_owned(),
            commands: (commands.into_iter())
                .map(|command| Box::new(command) as Box<dyn Command>)
                .collect(),
        }
    }

    /// Sets the cell of `key`'s member `member` to `value`.
    fn set(&self, key: &Key, member: &str, value: &Value) -> Result<SetCell> {
        Ok(SetCell {
            table: self.at.clone(),
            row: RowAt::Id(key.id),
            column: SlotId::new(member)?,
            text: self.text_of(member, value)?,
        })
    }

    /// `value` as the cell of the column `member` holds it.
    fn text_of(&self, member: &str, value: &Value) -> Result<String> {
        let column: &Column = (self.table.columns_by_slot_id())
            .remove(&SlotId::new(member)?)
            .with_internal_context(|| format!("keys of no column `{member}`"))?;
        cell_text(value, &column.column_type().column_encoding()?)
    }
}

fn interpolation_value(interpolation: Interpolation) -> Value {
    Value::Enum(EnumValue::from_option(&interpolation.option()))
}

/// The menu of `key`'s segment, a keyframe editor's or a colour ramp's: the interpolations a key
/// of its ValueType may use.
pub(super) fn interpolation_menu(
    ui: &mut Ui,
    key: &Key,
    edits: &KeyEdits,
    commands: &mut CommandQueue,
) -> Result<()> {
    ui.label("To the next key:");
    for option in Interpolation::options_of(key.value.value_type()) {
        let interpolation = Interpolation::from_int(option.as_int)
            .internal_context("an interpolation's option of no interpolation")?;
        if ui
            .selectable_label(key.interpolation == interpolation, &option.as_string)
            .clicked()
        {
            commands.push(edits.set_interpolation(key, interpolation)?);
            ui.close();
        }
    }
    Ok(())
}

/// The size of the render a widget asks for over `rect`, in physical pixels: `height` rows of
/// them when set, the rect's own otherwise.
pub(super) fn widget_size(ui: &Ui, rect: Rect, height: Option<u32>) -> ImageSize {
    let pixels_per_point = ui.ctx().pixels_per_point();
    ImageSize::new_clamped(
        (rect.width() * pixels_per_point).round() as u32,
        height.unwrap_or_else(|| (rect.height() * pixels_per_point).round() as u32),
    )
}
