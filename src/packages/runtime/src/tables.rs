//! The tables an app authors, which an executable reads by id (`OpReadTable`):
//! a store a simulation holds, which its owner fills from what it authored
//! and updates when a table changes. Each entry is at a version, which keys what reads
//! it, so an edit re-keys only that table's readers and nothing is hashed
//! per frame. The value store's neighbour (`value_store.rs`), with the same
//! idea of a key computed once at each write
//! (`257-Authored Tables in the Document.md`).

use crate::prelude::*;
use crate::{NodeId, SceneId};
use slots::SlotPath;
use std::collections::BTreeMap;

utils::hex_id!(
    /// Identifies an authored table for as long as it exists.
    TableId,
    "table"
);

impl TableId {
    /// The table the UiNode `node` of the authored scene `scene` holds of
    /// its input `slot` while nothing is wired into it, as
    /// `ValueKey::UnwiredNodeInput` keys its value.
    pub fn of_unwired_input(scene: SceneId, node: NodeId, slot: &SlotPath) -> Self {
        Self::from_raw(utils::stable_hash(&format!("{scene} {node} {slot}")))
    }
}

utils::hex_id!(
    /// Identifies a column of an authored table for as long as it exists,
    /// whatever it is renamed to or wherever it is moved.
    ColumnId,
    "column"
);

/// Where a read of an authored table (`OpReadTable`) finds its cells.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TableCellsSource {
    /// The table the store holds under `table`, keyed by its version; `cells_while_absent` until
    /// it holds it: no row for a table scene's, which its app fills in; the rows an input declares
    /// for the table a UiNode holds of it, which its app writes only once edited.
    Stored {
        table: TableId,
        cells_while_absent: Arc<TableCells>,
    },
    /// Cells of its own, which no app edits: the rows a default function sets on the function it
    /// places.
    Constant(Arc<TableCells>),
}

/// A table's cells as text, by column: what the store holds. A column
/// holds `row_count` cells.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct TableCells {
    pub row_count: usize,
    pub columns: BTreeMap<ColumnId, ColumnCells>,
}

/// A column's cells as text, and the encoding they are written for: a
/// executable compiled for another one of the column - retyped since - reads
/// them as cells nobody wrote (`OpReadTable`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ColumnCells {
    /// One that `LeafType::column_encoding` gives.
    pub encoding: Encoding,
    pub texts: Vec<String>,
}

/// The tables a simulation's executable reads, each at a version.
#[derive(Debug, Clone, Default)]
pub struct AuthoredTables {
    /// Each version is unique for the whole process (`Key::unique`), so two
    /// stores (a simulation's and the one replacing it) never give two
    /// contents one version, and the cache store, shared by every
    /// simulation, never mixes them up.
    tables: BTreeMap<TableId, (Key, Arc<TableCells>)>,
    /// Moves at every change, `None` before the first: what tells a call
    /// reading tables that one may have moved (`ExternalLeaf::AuthoredTables`).
    generation: Option<Key>,
}

impl AuthoredTables {
    pub fn new() -> Self {
        Self::default()
    }

    /// The table `id` holds `cells` from now on, at a new version.
    pub fn set(&mut self, id: TableId, cells: TableCells) {
        let version = Key::unique();
        self.tables.insert(id, (version, Arc::new(cells)));
        self.generation = Some(version);
    }

    pub fn remove(&mut self, id: TableId) {
        if self.tables.remove(&id).is_some() {
            self.generation = Some(Key::unique());
        }
    }

    pub fn ids(&self) -> impl Iterator<Item = TableId> + '_ {
        self.tables.keys().copied()
    }

    /// The table `id` and its version; `None` when the store lacks it.
    pub(crate) fn get(&self, id: TableId) -> Option<(Key, &Arc<TableCells>)> {
        self.tables
            .get(&id)
            .map(|(version, cells)| (*version, cells))
    }

    pub(crate) fn generation(&self) -> Option<Key> {
        self.generation
    }
}
