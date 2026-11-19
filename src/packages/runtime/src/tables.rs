//! The tables an app authors, which a module reads by id (`OpReadTable`):
//! a store a simulation holds, which its owner fills from what it authored
//! (the editor from its document, a player from its project) and updates
//! when a table changes. Each entry is at a version, which keys what reads
//! it, so an edit re-keys only that table's readers and nothing is hashed
//! per frame. An early piece of the value store, beside the blackboard
//! until it replaces both (`257-Authored Tables in the Document.md`).

use crate::prelude::*;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};

utils::hex_id!(
    /// Identifies an authored table for as long as it exists: the editor's
    /// is its scene's id.
    TableId,
    "table"
);

utils::hex_id!(
    /// Identifies a column of an authored table for as long as it exists,
    /// whatever it is renamed to or wherever it is moved.
    ColumnId,
    "column"
);

/// A table's cells as text, by column: what the store holds. A column
/// holds `row_count` cells.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TableCells {
    pub row_count: usize,
    pub columns: BTreeMap<ColumnId, Vec<String>>,
}

/// The tables a simulation's module reads, each at a version.
#[derive(Debug, Clone, Default)]
pub struct AuthoredTables {
    tables: BTreeMap<TableId, (u64, Arc<TableCells>)>,
    /// Moves at every change: what tells a call reading tables that one
    /// may have moved (`ExternalLeaf::AuthoredTables`).
    generation: u64,
}

/// Versions are drawn from one counter for the whole process, so two stores
/// (a simulation's and the one replacing it) never give two contents one
/// version, and the cache store, shared by every simulation, never mixes
/// them up.
fn next_version() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl AuthoredTables {
    pub fn new() -> Self {
        Self::default()
    }

    /// The table `id` holds `cells` from now on, at a new version.
    pub fn set(&mut self, id: TableId, cells: TableCells) {
        let version = next_version();
        self.tables.insert(id, (version, Arc::new(cells)));
        self.generation = version;
    }

    pub fn remove(&mut self, id: TableId) {
        if self.tables.remove(&id).is_some() {
            self.generation = next_version();
        }
    }

    pub fn ids(&self) -> impl Iterator<Item = TableId> + '_ {
        self.tables.keys().copied()
    }

    /// The table `id` and its version; `None` when the store lacks it.
    pub(crate) fn get(&self, id: TableId) -> Option<(u64, &Arc<TableCells>)> {
        self.tables
            .get(&id)
            .map(|(version, cells)| (*version, cells))
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }
}
