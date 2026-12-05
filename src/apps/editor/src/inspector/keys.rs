//! The keys of a `KeyframeTable` a UiNode holds for one of its inputs, as the Inspector's widgets
//! read them out of its cells and edit them, through the table commands: each key a row, known by
//! its `RowId`, addressed by its index in the rows as the user ordered them.

use crate::command::commands::history::{Batch, EndEntry};
use crate::command::commands::table::{AddRow, RemoveRow, SetCell};
use crate::command::{CoalesceKey, Command};
use crate::document::TableAt;
use slots::prelude::glam::DVec2;
use slots::{Interpolation, KeyframeTable, SlotId};
use table::{AuthoredTable, RowId};
use utils::{Result, ResultExt, user_error};

/// One key, read out of its row.
#[derive(Clone, Debug)]
pub(super) struct Key {
    pub id: RowId,
    /// Its index in the rows, which the commands address it by.
    pub row: usize,
    pub position: f64,
    /// Its value's components: one for a number, `r g b a` for a colour (sRGB, straight).
    pub value: Vec<f64>,
    pub interpolation: Interpolation,
    /// A scalar key's Bezier handles, offsets from it in (position, value); zero for another.
    pub left_handle: DVec2,
    pub right_handle: DVec2,
}

impl Key {
    /// Its value as one number: its first component.
    pub fn scalar(&self) -> f64 {
        self.value.first().copied().unwrap_or_default()
    }

    pub fn point(&self) -> DVec2 {
        DVec2::new(self.position, self.scalar())
    }
}

/// The keys of `table`, sorted by position - two at one position as the user ordered them - as
/// the code reading them packs them.
pub(super) fn read_keys(table: &AuthoredTable) -> Result<Vec<Key>> {
    let columns = table.columns_by_slot_id();
    let cell = |row: &table::Row, member: &str| -> Result<Option<String>> {
        let Some(column) = columns.get(&SlotId::new(member)?) else {
            return Ok(None);
        };
        AuthoredTable::cell(row, column).map(|text| Some(text.to_owned()))
    };
    let mut keys = (table.rows.iter().enumerate())
        .map(|(index, row)| -> Result<Key> {
            let numbers = |member: &str| -> Result<Vec<f64>> {
                cell(row, member)?.map_or(Ok(Vec::new()), |text| numbers_of(&text))
            };
            let first = |member: &str| -> Result<f64> {
                Ok(numbers(member)?.first().copied().unwrap_or_default())
            };
            let vector = |member: &str| -> Result<DVec2> {
                let components = numbers(member)?;
                Ok(match components.as_slice() {
                    [x, y] => DVec2::new(*x, *y),
                    _ => DVec2::ZERO,
                })
            };
            Ok(Key {
                id: row.id,
                row: index,
                position: first(KeyframeTable::POSITION)?,
                value: numbers(KeyframeTable::VALUE)?,
                interpolation: interpolation_of(first(KeyframeTable::INTERPOLATION)?),
                left_handle: vector(KeyframeTable::LEFT_HANDLE)?,
                right_handle: vector(KeyframeTable::RIGHT_HANDLE)?,
            })
        })
        .collect::<Result<Vec<_>>>()
        .context("reading the keys")?;
    keys.sort_by(|a, b| a.position.total_cmp(&b.position));
    Ok(keys)
}

/// The numbers a cell holds, separated by spaces.
fn numbers_of(text: &str) -> Result<Vec<f64>> {
    (text.split_whitespace())
        .map(|part| {
            part.parse::<f64>()
                .map_err(|_| user_error!("`{part}` is not a number"))
        })
        .collect()
}

/// The interpolation an option's number names: a number of no option is held, as a shader
/// reading it does.
fn interpolation_of(number: f64) -> Interpolation {
    [Interpolation::Linear, Interpolation::Bezier]
        .into_iter()
        .find(|interpolation| interpolation.option().as_int as f64 == number)
        .unwrap_or(Interpolation::Constant)
}

/// The commands editing the keys of the table at `at`.
pub(super) struct KeyEdits<'a> {
    pub at: &'a TableAt,
}

impl KeyEdits<'_> {
    /// Sets the cell of `key`'s member `member` to `text`.
    pub fn set(&self, key: &Key, member: &str, text: String) -> Result<SetCell> {
        Ok(SetCell {
            table: self.at.clone(),
            row: key.row,
            column: SlotId::new(member)?,
            text,
        })
    }

    pub fn set_position(&self, key: &Key, position: f64) -> Result<SetCell> {
        self.set(key, KeyframeTable::POSITION, number_text(position))
    }

    pub fn set_value(&self, key: &Key, components: &[f64]) -> Result<SetCell> {
        self.set(key, KeyframeTable::VALUE, numbers_text(components))
    }

    pub fn set_interpolation(&self, key: &Key, interpolation: Interpolation) -> Result<SetCell> {
        let number = interpolation.option().as_int;
        self.set(key, KeyframeTable::INTERPOLATION, format!("{number}"))
    }

    pub fn set_handle(&self, key: &Key, member: &str, offset: DVec2) -> Result<SetCell> {
        self.set(key, member, numbers_text(&[offset.x, offset.y]))
    }

    /// Ends the undo entry of the edits of `key`'s row: a drag of it released.
    pub fn end_entry(&self, key: &Key) -> EndEntry {
        EndEntry {
            key: CoalesceKey::TableRow {
                table: self.at.clone(),
                row: key.row,
            },
        }
    }

    pub fn remove(&self, key: &Key) -> RemoveRow {
        RemoveRow {
            table: self.at.clone(),
            row: key.row,
        }
    }

    /// Adds a key last among `keys`, at `position`, of `value`, its segment as `interpolation`
    /// says: one undo entry.
    pub fn add(
        &self,
        keys: &[Key],
        position: f64,
        value: &[f64],
        interpolation: Interpolation,
    ) -> Result<Batch> {
        let added = Key {
            id: RowId::from_raw(0),
            row: keys.len(),
            position,
            value: value.to_vec(),
            interpolation,
            left_handle: DVec2::ZERO,
            right_handle: DVec2::ZERO,
        };
        let commands: Vec<Box<dyn Command>> = vec![
            Box::new(AddRow {
                table: Some(self.at.clone()),
                at: None,
            }),
            Box::new(self.set_position(&added, position)?),
            Box::new(self.set_value(&added, value)?),
            Box::new(self.set_interpolation(&added, interpolation)?),
        ];
        Ok(Batch {
            label: "Add a key".to_owned(),
            commands,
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
}

/// `number` as a cell holds it: the shortest text reading back as it.
fn number_text(number: f64) -> String {
    format!("{number}")
}

fn numbers_text(numbers: &[f64]) -> String {
    (numbers.iter().map(|number| number_text(*number)))
        .collect::<Vec<_>>()
        .join(" ")
}
