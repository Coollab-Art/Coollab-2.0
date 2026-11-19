//! A Table as a scene: no input, the Table as its output. Its source is the
//! schema - the columns, each a member contract with its label - and the
//! rows, a CSV file located as its holder locates it: for a table the user
//! edits, a file the editor writes from the rows its project holds, located
//! with no content hash, so a change to the rows is read again by the file's
//! version with no recompile (`246-File Versions.md`); a CSV imported as it
//! is, hashed. A change to the schema recompiles. [`CsvCells`] is what an
//! editor edits the rows as.

mod cells;

pub use cells::CsvCells;

use compiler::compile_unit;
use compiler::data_graph::DataGraph;
use compiler::ir::DtnConstant;
use compiler::table::DtnLoadCsv;
use runtime::operations::{CsvRows, Module, csv_cell_encoding};
use scene_format::{FileOnDisk, SceneFormat};
use serde::{Deserialize, Serialize};
use slots::prelude::PathValue;
use slots::{
    ArchetypePart, BundleContract, ElementRole, Interface, OutputSlot, OutputSlotContract,
    Produces, Role, Shape, SimpleType, SlotId, SlotType, TypeKind,
};
use std::path::Path;
use strum::IntoEnumIterator;
use tasks::TaskContext;
use utils::{Error, Result, ResultExt, internal_error};

/// The name the rows' file goes by in `files_by_name` and `try_map_files`,
/// the same in every table source.
const ROWS_FILE_KEY: &str = "rows";

/// A Table's schema and its rows, located as its holder locates them.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TableSource<Location> {
    /// In the Table's order.
    #[schemars(with = "Vec<serde_json::Value>")]
    pub columns: Vec<ColumnDeclaration>,
    /// A CSV whose header gives each column its id (`CsvRows`).
    pub rows: Location,
}

/// A column as its author declares it: its contract, a buffer of `kind`
/// playing `role`, and what only the UI reads.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ColumnDeclaration {
    pub id: SlotId,
    pub kind: TypeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<Role>,
    /// The header it was proposed from, when it differs from its id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    // TODO(Tables) its editing spec, which picks its cell widget in the table
    // view in place of its kind: `ValueMetadata` is neither `Eq` nor `Hash`,
    // which a source must be.
}

/// The kinds a column can be declared as, each of which a CSV holds
/// (`csv_cell_encoding`).
pub const COLUMN_KINDS: [TypeKind; 3] = [TypeKind::Number, TypeKind::Integer, TypeKind::Text];

impl<Location> TableSource<Location> {
    /// Whether it declares a column `id`.
    pub fn has_column(&self, id: &SlotId) -> bool {
        self.columns.iter().any(|column| column.id == *id)
    }

    /// Its one file, by name.
    pub fn files_by_name(&self) -> impl Iterator<Item = (&str, &Location)> {
        std::iter::once((ROWS_FILE_KEY, &self.rows))
    }

    /// The same source, its file located where `locate` says from its name
    /// and where it is located now.
    pub fn try_map_files<To, E>(
        &self,
        mut locate: impl FnMut(&str, &Location) -> std::result::Result<To, E>,
    ) -> std::result::Result<TableSource<To>, E> {
        Ok(TableSource {
            columns: self.columns.clone(),
            rows: locate(ROWS_FILE_KEY, &self.rows)?,
        })
    }

    /// Its output: a Table of the columns a CSV can hold. Also why each
    /// other column is left out.
    fn table(&self) -> Result<(OutputSlotContract, Vec<Error>)> {
        let mut left_out = Vec::new();
        let columns = self
            .columns
            .iter()
            .filter_map(|column| match column.contract() {
                Ok(contract) => Some(contract),
                Err(error) => {
                    left_out.push(error.context(format!("the column `{}` is left out", column.id)));
                    None
                }
            })
            .collect();
        let table = BundleContract::new(columns, true).context("reading the table's columns")?;
        let output = OutputSlotContract::bundle(SlotId::new("table")?, table)
            .with_role(Role::Archetype(ArchetypePart::GeneratorOutput));
        Ok((output, left_out))
    }
}

impl ColumnDeclaration {
    /// Playing no role, labelled by its id.
    pub fn new(id: SlotId, kind: TypeKind) -> Self {
        Self {
            id,
            kind,
            role: None,
            label: None,
        }
    }

    /// Errs on a kind a CSV column can't hold yet.
    fn contract(&self) -> Result<OutputSlotContract> {
        let contract = OutputSlotContract::new(
            self.id.clone(),
            SimpleType::shaped(self.kind, Shape::Buffer),
            Produces::Fixed(csv_cell_encoding(self.kind)?),
        );
        Ok(match &self.role {
            Some(role) => contract.with_role(role.clone()),
            None => contract,
        })
    }
}

impl SceneFormat for TableSource<FileOnDisk> {
    fn recognizes(path: &Path) -> bool {
        utils::extension_lowercase(path).as_deref() == Some("csv")
    }

    // TODO(Web) a file the user picked reaches a browser build as bytes, not
    // a path.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(
            clippy::disallowed_methods,
            reason = "reading from a path is the TODO(Web) above"
        )
    )]
    fn read(path: &Path) -> Result<Self> {
        let bytes =
            std::fs::read(path).with_context(|| format!("could not read '{}'", path.display()))?;
        Ok(TableSource {
            columns: propose_columns(&bytes)
                .with_context(|| format!("reading the table '{}'", path.display()))?,
            // As `FileOnDisk::hashed` would, without reading the file again.
            rows: FileOnDisk {
                path: path.to_owned(),
                content_hash: Some(utils::stable_hash_of_bytes(&bytes)),
            },
        })
    }

    /// A column of a kind a CSV can't hold (none of `COLUMN_KINDS`, from a
    /// project written by hand) is left out, with a warning: the others still
    /// load.
    fn interface(&self) -> Result<(Interface, Vec<Error>)> {
        let (table, left_out) = self.table()?;
        Ok((
            Interface {
                inputs: Vec::new(),
                outputs: vec![OutputSlot::new(table)],
            },
            left_out,
        ))
    }

    /// `scene_name` labels the load. Quick: the rows are read when the
    /// module runs.
    async fn compile(&self, scene_name: &str, task: &TaskContext) -> Result<(Module, Vec<Error>)> {
        let (table, _) = self.table()?;
        let SlotType::Bundle { bundle, .. } = table.slot_type() else {
            return Err(internal_error!("a Table is not a Bundle"));
        };
        let mut graph = DataGraph::new();
        let path = graph.add_node(DtnConstant::new(PathValue::new(self.rows.path.clone())));
        let mut load = DtnLoadCsv::new(bundle)?;
        load.label = Some(scene_name.to_owned());
        load.content_hash = self.rows.content_hash;
        load.path.connect(path);
        let table = graph.add_node(load);
        graph.set_output(table);
        compile_unit(Box::new(graph), task).await
    }
}

/// The columns a CSV's header proposes, all editable once stored: ids from
/// the headers ([`CsvRows`]), Number where every cell is a number and
/// Text otherwise, and the element role whose name a header gives
/// (`position`, `color`...).
fn propose_columns(bytes: &[u8]) -> Result<Vec<ColumnDeclaration>> {
    let mut csv = CsvRows::read(bytes)?;
    let mut is_numeric_column = vec![true; csv.header().len()];
    while let Some((_, record)) = csv.next_row()? {
        for (cell, is_numeric) in record.iter().zip(&mut is_numeric_column) {
            *is_numeric &= cell.parse::<f64>().is_ok();
        }
    }
    let headers = csv.header();
    Ok(SlotId::normalized_distinct(headers, &[])
        .into_iter()
        .zip(headers)
        .zip(is_numeric_column)
        .map(|((id, header), is_numeric)| ColumnDeclaration {
            role: ElementRole::iter()
                .find(|role| role.slot_id() == id)
                .map(Role::Element),
            label: (header != id.as_str()).then(|| header.to_owned()),
            kind: if is_numeric {
                TypeKind::Number
            } else {
                TypeKind::Text
            },
            id,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn columns(csv: &str) -> Vec<ColumnDeclaration> {
        propose_columns(csv.as_bytes()).unwrap()
    }

    fn source(columns: Vec<ColumnDeclaration>) -> TableSource<FileOnDisk> {
        TableSource {
            columns,
            rows: FileOnDisk {
                path: "table.csv".into(),
                content_hash: None,
            },
        }
    }

    #[test]
    fn ids_come_from_the_headers_kept_apart_when_they_collide() {
        let ids: Vec<String> = columns("Word Weight,word_weight,  Count \n1,2,3\n")
            .into_iter()
            .map(|column| column.id.to_string())
            .collect();
        assert_eq!(ids, ["word_weight", "word_weight_2", "count"]);
    }

    /// The header stays the column's label, so the user still sees it.
    #[test]
    fn a_header_that_is_not_an_id_becomes_the_label() {
        let columns = columns("Word Weight,count\n1,2\n");
        assert_eq!(columns[0].label.as_deref(), Some("Word Weight"));
        assert_eq!(columns[1].label, None);
    }

    #[test]
    fn a_column_is_a_number_only_when_every_cell_is_one() {
        let kinds: Vec<TypeKind> = columns("word,weight,mixed\nstar,1.5,2\nwars,-3,n/a\n")
            .into_iter()
            .map(|column| column.kind)
            .collect();
        assert_eq!(kinds, [TypeKind::Text, TypeKind::Number, TypeKind::Text]);
    }

    #[test]
    fn a_header_naming_an_element_role_plays_it() {
        let roles: Vec<Option<Role>> = columns("Color,ID,weight\n1,2,3\n")
            .into_iter()
            .map(|column| column.role)
            .collect();
        assert_eq!(roles, [Some(Role::Element(ElementRole::Color)), None, None]);
    }

    fn column_ids(source: &TableSource<FileOnDisk>) -> (Vec<String>, usize) {
        let (interface, warnings) = source.interface().unwrap();
        let SlotType::Bundle { bundle, .. } = interface.outputs[0].contract.slot_type() else {
            panic!("a Table is a Bundle");
        };
        let ids = bundle
            .members()
            .iter()
            .map(|member| member.id.to_string())
            .collect();
        (ids, warnings.len())
    }

    #[test]
    fn a_text_column_is_a_column_of_the_table() {
        let source = source(columns("word,weight\nstar,1\n"));
        assert_eq!(
            column_ids(&source),
            (vec!["word".into(), "weight".into()], 0)
        );
    }

    /// A kind no CSV holds, which only a hand-written project can declare:
    /// the other columns still make a Table.
    #[test]
    fn a_column_of_a_kind_no_csv_holds_is_left_out_with_a_warning() {
        let mut declared = columns("word,weight\nstar,1\n");
        declared[0].kind = TypeKind::Color;
        assert_eq!(column_ids(&source(declared)), (vec!["weight".into()], 1));
    }

    /// The schema is stored in a project: it must read back as it was.
    #[test]
    fn a_source_round_trips_through_json() {
        let source = source(columns("Position,weight\n1,2\n"));
        let json = serde_json::to_string(&source).unwrap();
        let read: TableSource<FileOnDisk> = serde_json::from_str(&json).unwrap();
        assert_eq!(read, source);
    }

    #[test]
    fn reading_a_csv_file_proposes_its_schema_and_hashes_its_rows() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("words.csv");
        std::fs::write(&path, "word,weight\nstar,3\n").unwrap();
        assert!(TableSource::<FileOnDisk>::recognizes(&path));
        let source = TableSource::<FileOnDisk>::read(&path).unwrap();
        assert_eq!(source.columns.len(), 2);
        assert!(source.rows.content_hash.is_some());
    }
}
