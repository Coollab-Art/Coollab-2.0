//! The keys of a `KeyframeTable` a UiNode holds for one of its inputs, as the Inspector's widgets
//! read them out of its cells and edit them, through the table commands: each key a row, known by
//! its `RowId`. And what the keyframe editor and the colour ramp share.

use crate::command::commands::history::EndEntry;
use crate::command::commands::table::{AddRow, RemoveRow, RowAt, SetCell};
use crate::command::{CoalesceKey, CommandQueue};
use crate::document::TableAt;
use crate::preview::physical_size;
use egui::emath::GuiRounding;
use egui::{Pos2, Rangef, Rect, Response, Ui};
use slots::prelude::glam::DVec2;
use slots::prelude::{EnumValue, NumberValue, Value, Vector2Value};
use slots::{EnumValueBridge, Interpolation, KeyframeTable, SlotId};
use std::sync::Arc;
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
fn read_keys(table: &AuthoredTable) -> Result<Vec<Key>> {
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

/// The keys of `table`, read out of its cells only when the document moved past `revision`
/// (`Document::revision`) since they were last read for `at`: a widget asks for them every frame.
pub(super) fn cached_keys(
    ui: &Ui,
    at: &TableAt,
    revision: u64,
    table: &AuthoredTable,
) -> Result<Arc<Vec<Key>>> {
    let id = egui::Id::unique(("keys", at));
    let cached: Option<(u64, Arc<Vec<Key>>)> = ui.data(|data| data.get_temp(id));
    if let Some((read_at, keys)) = cached
        && read_at == revision
    {
        return Ok(keys);
    }
    let keys = Arc::new(read_keys(table)?);
    ui.data_mut(|data| data.insert_temp(id, (revision, keys.clone())));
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

    /// Adds a key last, at `position`, of `value`, its segment as `interpolation` says: its row
    /// `id` when set, for a caller selecting it, a fresh one otherwise.
    pub fn add(
        &self,
        id: Option<RowId>,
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
            id,
        })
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
        cell_text(value, &column.column_type().column_storage()?.encoding())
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
    for interpolation in Interpolation::usable_by(key.value.value_type()) {
        if ui
            .selectable_label(key.interpolation == interpolation, interpolation.label())
            .clicked()
        {
            commands.push(edits.set_interpolation(key, interpolation)?);
            ui.close();
        }
    }
    Ok(())
}

/// `rect` with its edges on physical pixels, for a widget render drawn over it: the render, of its
/// physical size, maps onto them one to one, and a painter clipped to it, its scissor rounded to
/// pixels, cuts no row of it off while what is painted unclipped behind it covers that row.
pub(super) fn on_pixels(ui: &Ui, rect: Rect) -> Rect {
    rect.round_to_pixels(ui.pixels_per_point())
}

/// The size of the render a widget asks for over `rect`, in physical pixels: `height` rows of
/// them when set, the rect's own otherwise.
pub(super) fn widget_size(ui: &Ui, rect: Rect, height: Option<u32>) -> ImageSize {
    let size = physical_size(ui, rect.size());
    match height {
        Some(height) => ImageSize::new_clamped(size.width(), height),
        None => size,
    }
}

/// The first items of a key's menu: delete the key, and set how its segment goes to the
/// next key.
pub(super) fn key_menu_head(
    ui: &mut Ui,
    key: &Key,
    edits: &KeyEdits,
    commands: &mut CommandQueue,
) -> Result<()> {
    if ui.button("Delete the key").clicked() {
        commands.push(edits.remove(key));
        ui.close();
    }
    ui.separator();
    interpolation_menu(ui, key, edits, commands)
}

/// The key whose menu is open on `response`, and the key after it: a right click opens the menu
/// of the key `key_at` finds under it, and none once its key is gone.
pub(super) fn menu_key<'k>(
    response: &Response,
    keys: &'k [Key],
    menu_on: &mut Option<RowId>,
    key_at: impl FnOnce(Pos2) -> Option<RowId>,
) -> Option<(&'k Key, Option<&'k Key>)> {
    if response.secondary_clicked()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        *menu_on = key_at(pointer);
    }
    let id = (*menu_on)?;
    let mut from_key = keys.iter().skip_while(|key| key.id != id);
    let Some(key) = from_key.next() else {
        *menu_on = None;
        return None;
    };
    Some((key, from_key.next()))
}

/// The last key at or before `position`.
pub(super) fn key_before(keys: &[Key], position: f64) -> Option<&Key> {
    keys.iter().rev().find(|key| key.position <= position)
}

/// How a key added at `position` goes to the next one: as the segment it falls in does.
pub(super) fn interpolation_before(keys: &[Key], position: f64) -> Interpolation {
    key_before(keys, position).map_or(Interpolation::Linear, |before| before.interpolation)
}

/// The item of `candidates` nearest the pointer, each with its distance to it, within `radius`.
pub(super) fn nearest_within<T>(
    candidates: impl Iterator<Item = (T, f32)>,
    radius: f32,
) -> Option<T> {
    candidates
        .filter(|(_, distance)| *distance <= radius)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(candidate, _)| candidate)
}

/// The lowest and highest of the finite `numbers`; `None` for none.
pub(super) fn span_of(numbers: impl Iterator<Item = f64>) -> Option<DVec2> {
    (numbers.filter(|number| number.is_finite())).fold(None, |span: Option<DVec2>, number| {
        Some(span.map_or(DVec2::splat(number), |span| {
            DVec2::new(span.x.min(number), span.y.max(number))
        }))
    })
}

/// Where data spans along one axis of the screen: `span` (its first number at `screen.min`,
/// which may be the higher) over `screen`.
#[derive(Clone, Copy)]
pub(super) struct AxisMapping {
    pub screen: Rangef,
    pub span: DVec2,
}

impl AxisMapping {
    pub fn to_screen(self, data: f64) -> f32 {
        let along = (data - self.span.x) / (self.span.y - self.span.x);
        self.screen.min + along as f32 * self.screen.span()
    }

    pub fn to_data(self, screen: f32) -> f64 {
        let along = f64::from((screen - self.screen.min) / self.screen.span());
        self.span.x + along * (self.span.y - self.span.x)
    }

    /// The data one point of the screen spans.
    pub fn data_per_point(self) -> f64 {
        (self.span.y - self.span.x) / f64::from(self.screen.span())
    }
}
