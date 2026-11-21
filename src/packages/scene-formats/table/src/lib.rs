//! A Table as a scene: no input, the Table as its output. Its source is the
//! schema - the columns, each a member contract with its label - and where
//! its rows are ([`RowsLocation`]): a CSV file located as its holder locates it,
//! an import, or the tables store of the simulation reading it, for a table
//! authored in an app ([`AuthoredTable`]), so an edit to its cells is read
//! again by the table's version with no recompile. A change to the schema
//! recompiles. [`CsvCells`] is what importing a CSV reads and exporting a
//! table writes. A CSV's columns `position x`, `position y` read as one
//! column of vectors, `position` (`proposal.rs`), whichever way its rows
//! are read.

mod authored;
mod cells;
mod proposal;

pub use authored::{AuthoredTable, Column, Row, RowId};
pub use cells::CsvCells;

use compiler::BoundSlots;
use compiler::data_graph::DataGraph;
use compiler::ir::{DtnConstant, DtnReadTable};
use compiler::table::DtnLoadCsv;
use proposal::propose_columns;
use runtime::{ColumnId, TableId};
use scene_format::{FileFormat, FileOnDisk, ReadBy, SceneFormat};
use serde::{Deserialize, Serialize};
use slots::prelude::PathValue;
use slots::{
    ArchetypePart, BundleContract, Interface, OutputSlot, OutputSlotContract, Produces, Role,
    Shape, SimpleType, SlotId, TypeKind,
};
use std::path::Path;
use tasks::TaskContext;
use utils::{Error, OptionExt, Result, ResultExt};

/// The name the rows' file goes by in `files_by_name` and `try_map_files`,
/// the same in every table source read from a CSV.
const ROWS_FILE_KEY: &str = "rows";

/// A Table's schema and where its rows are.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TableSource<Location> {
    /// In the Table's order.
    #[schemars(with = "Vec<serde_json::Value>")]
    pub columns: Vec<ColumnDeclaration>,
    pub rows: RowsLocation<Location>,
}

/// Where a Table's rows are.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
// A CSV's location as it is, so a source stored before authored tables
// existed reads as it was written.
#[serde(untagged)]
pub enum RowsLocation<Location> {
    /// A CSV whose header gives each column its id (`CsvRows`) - a vector's
    /// or a colour's, one per component (`csv_column_ids`) - located as its
    /// holder locates it.
    Csv(Location),
    /// The table `table` of the tables store (`runtime::AuthoredTables`),
    /// each of `columns` - a column's id, in the order of the source's
    /// columns - read as that column.
    Authored {
        table: TableId,
        columns: Vec<ColumnId>,
    },
}

/// A column as its author declares it: its contract, a buffer of `kind`
/// playing `role`, and what only the UI reads.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ColumnDeclaration {
    pub id: SlotId,
    pub kind: TypeKind,
    /// A colour's, `Some` once normalized ([`ColumnAlpha::for_kind`]); `None`
    /// for any other kind, and for a colour written without one, read as
    /// opaque.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha: Option<ColumnAlpha>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<Role>,
    /// The header or the name it was declared from, when it differs from
    /// its id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    // TODO(Tables) its editing spec (`slots::EditingSpec`), which picks its
    // cell widget in the table view in place of its kind.
}

/// The kinds a column can be declared as, each of which a CSV holds
/// (`SimpleType::column_encoding`).
pub const COLUMN_KINDS: [TypeKind; 8] = [
    TypeKind::Number,
    TypeKind::Integer,
    TypeKind::Text,
    TypeKind::Bool,
    TypeKind::Vector2,
    TypeKind::Vector3,
    TypeKind::Vector4,
    TypeKind::Color,
];

/// How each colour of a colour column relates to its alpha, as a
/// [`slots::AlphaEncoding`] says it: straight, as a CSV and a picker hold a
/// colour, or opaque. Never premultiplied: nobody writes a cell that way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub enum ColumnAlpha {
    /// Its alpha beside it.
    Straight,
    /// No alpha.
    Opaque,
}

impl ColumnAlpha {
    /// The alpha a column of `kind` declared with `declared` has: a colour's,
    /// opaque when it declares none; none for any other kind.
    pub fn for_kind(kind: TypeKind, declared: Option<ColumnAlpha>) -> Option<ColumnAlpha> {
        match kind {
            TypeKind::Color => Some(declared.unwrap_or(ColumnAlpha::Opaque)),
            _ => None,
        }
    }
}

/// A column's type: a buffer of `kind`, its alpha beside it when straight. A
/// colour declaring none is opaque; an alpha on another kind is no type a
/// column holds (`SimpleType::column_encoding` errs).
pub fn column_type(kind: TypeKind, alpha: Option<ColumnAlpha>) -> SimpleType {
    let column = SimpleType::shaped(kind, Shape::Buffer);
    match alpha {
        Some(ColumnAlpha::Straight) => column.with_alpha(),
        Some(ColumnAlpha::Opaque) | None => column,
    }
}

impl<Location> TableSource<Location> {
    /// Its file, by name: none for an authored table.
    pub fn files_by_name(&self) -> impl Iterator<Item = (&str, &Location)> {
        let file = match &self.rows {
            RowsLocation::Csv(location) => Some((ROWS_FILE_KEY, location)),
            RowsLocation::Authored { .. } => None,
        };
        file.into_iter()
    }

    /// The same source, its file located where `locate` says from its name
    /// and where it is located now.
    pub fn try_map_files<To, E>(
        &self,
        mut locate: impl FnMut(&str, &Location) -> std::result::Result<To, E>,
    ) -> std::result::Result<TableSource<To>, E> {
        let rows = match &self.rows {
            RowsLocation::Csv(location) => RowsLocation::Csv(locate(ROWS_FILE_KEY, location)?),
            RowsLocation::Authored { table, columns } => RowsLocation::Authored {
                table: *table,
                columns: columns.clone(),
            },
        };
        Ok(TableSource {
            columns: self.columns.clone(),
            rows,
        })
    }

    /// Its output: a Table of the columns a table can hold, and the index of
    /// each of them in `columns`. Also why each other column is left out.
    fn output_contract_and_kept_columns(
        &self,
    ) -> Result<(OutputSlotContract, Vec<usize>, Vec<Error>)> {
        let mut left_out = Vec::new();
        let mut kept = Vec::new();
        let mut contracts = Vec::new();
        for (index, column) in self.columns.iter().enumerate() {
            match column.contract() {
                Ok(contract) => {
                    kept.push(index);
                    contracts.push(contract);
                }
                Err(error) => {
                    left_out.push(error.context(format!("the column `{}` is left out", column.id)));
                }
            }
        }
        let table = BundleContract::new(contracts, true).context("reading the table's columns")?;
        let output = OutputSlotContract::bundle(SlotId::new("table")?, table)
            .with_role(Role::Archetype(ArchetypePart::GeneratorOutput));
        Ok((output, kept, left_out))
    }
}

impl ColumnDeclaration {
    /// Playing no role, labelled by its id.
    pub fn new(id: SlotId, kind: TypeKind) -> Self {
        Self {
            id,
            kind,
            alpha: ColumnAlpha::for_kind(kind, None),
            role: None,
            label: None,
        }
    }

    pub fn column_type(&self) -> SimpleType {
        column_type(self.kind, self.alpha)
    }

    /// Errs on a kind a table column can't hold yet.
    fn contract(&self) -> Result<OutputSlotContract> {
        let column_type = self.column_type();
        let encoding = column_type.column_encoding()?;
        let contract =
            OutputSlotContract::new(self.id.clone(), column_type, Produces::Fixed(encoding));
        Ok(match &self.role {
            Some(role) => contract.with_role(role.clone()),
            None => contract,
        })
    }

    /// What it is called to the user: its label, or its id.
    pub fn name(&self) -> &str {
        self.label.as_deref().unwrap_or(self.id.as_str())
    }
}

impl FileFormat for TableSource<FileOnDisk> {
    fn extensions() -> Vec<&'static str> {
        vec!["csv"]
    }

    fn reads() -> Vec<(&'static str, ReadBy)> {
        Vec::new()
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
            rows: RowsLocation::Csv(FileOnDisk {
                path: path.to_owned(),
                content_hash: Some(utils::stable_hash_of_bytes(&bytes)),
            }),
        })
    }
}

impl SceneFormat for TableSource<FileOnDisk> {
    /// A column of a kind a table can't hold (none of `COLUMN_KINDS`, from a
    /// project written by hand) is left out, with a warning: the others still
    /// load.
    fn interface(&self) -> Result<(Interface, Vec<Error>)> {
        let (table, _, left_out) = self.output_contract_and_kept_columns()?;
        Ok((
            Interface {
                inputs: Vec::new(),
                outputs: vec![OutputSlot::new(table)],
                functions: Vec::new(),
            },
            left_out,
        ))
    }

    /// `scene_name` labels the read. Quick: the rows are read when the
    /// module runs.
    async fn build_graph(
        &self,
        scene_name: &str,
        _: &BoundSlots,
        _: &TaskContext,
    ) -> Result<(DataGraph, Vec<Error>)> {
        let (table, kept, _) = self.output_contract_and_kept_columns()?;
        let table_type = table
            .slot_type()
            .as_table()
            .internal_context("a table scene outputs no Table")?;
        let mut graph = DataGraph::new();
        let table = match &self.rows {
            RowsLocation::Csv(file) => {
                let path = graph.add_node(DtnConstant::new(PathValue::new(file.path.clone())));
                let mut load = DtnLoadCsv::new(table_type)?;
                load.label = Some(scene_name.to_owned());
                load.content_hash = file.content_hash;
                load.path.connect(path);
                graph.add_node(load)
            }
            RowsLocation::Authored { table, columns } => {
                let read_as = kept
                    .iter()
                    .map(|&index| {
                        let id = columns.get(index).with_internal_context(|| {
                            format!("the table {table} names no id for its column {index}")
                        })?;
                        let name = self.columns.get(index).map_or("", ColumnDeclaration::name);
                        Ok((*id, name.to_owned()))
                    })
                    .collect::<Result<Vec<_>>>()?;
                let mut read = DtnReadTable::new(*table, table_type, &read_as)?;
                read.label = Some(scene_name.to_owned());
                graph.add_node(read)
            }
        };
        graph.set_output(table);
        Ok((graph, Vec::new()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::{AlphaEncoding, Encoding, SlotType};

    fn columns(csv: &str) -> Vec<ColumnDeclaration> {
        propose_columns(csv.as_bytes()).unwrap()
    }

    fn source(columns: Vec<ColumnDeclaration>) -> TableSource<FileOnDisk> {
        TableSource {
            columns,
            rows: RowsLocation::Csv(FileOnDisk {
                path: "table.csv".into(),
                content_hash: None,
            }),
        }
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

    /// A linked CSV's components merge as an import's do.
    #[test]
    fn merged_components_are_one_member_of_the_table() {
        let source = source(columns(
            "position x,position y,c r,c g,c b,c a
1,2,1,0,0,1
",
        ));
        let (interface, warnings) = source.interface().unwrap();
        assert!(warnings.is_empty());
        let SlotType::Bundle { bundle, .. } = interface.outputs[0].contract.slot_type() else {
            panic!("a Table is a Bundle");
        };
        let members = bundle.members();
        assert_eq!(
            members[0].slot_type,
            SlotType::Simple(column_type(TypeKind::Vector2, None))
        );
        assert_eq!(
            members[0].role,
            Some(Role::Element(slots::ElementRole::Position))
        );
        assert_eq!(
            members[1].slot_type,
            SlotType::Simple(column_type(TypeKind::Color, Some(ColumnAlpha::Straight)))
        );
    }

    /// A colour column's values are stored with the alpha it declares, a
    /// colour declaring none as opaque.
    #[test]
    fn a_colour_column_stores_the_alpha_it_declares() {
        let stored_alpha = |alpha| {
            let declared = ColumnAlpha::for_kind(TypeKind::Color, alpha);
            let encoding = column_type(TypeKind::Color, declared)
                .column_encoding()
                .unwrap();
            let Encoding::Color { alpha, .. } = encoding else {
                panic!("a colour column stores colours");
            };
            alpha
        };
        assert_eq!(
            stored_alpha(Some(ColumnAlpha::Straight)),
            AlphaEncoding::Straight
        );
        assert_eq!(
            stored_alpha(Some(ColumnAlpha::Opaque)),
            AlphaEncoding::Opaque
        );
        assert_eq!(stored_alpha(None), AlphaEncoding::Opaque);
    }

    /// Only a colour has an alpha: on another kind it is no type a column
    /// holds.
    #[test]
    fn an_alpha_on_another_kind_is_refused() {
        assert_eq!(
            ColumnAlpha::for_kind(TypeKind::Number, Some(ColumnAlpha::Straight)),
            None
        );
        let typed = column_type(TypeKind::Number, Some(ColumnAlpha::Straight));
        assert!(typed.column_encoding().is_err());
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
        declared[0].kind = TypeKind::Radiance;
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

    /// A CSV source keeps the form it was stored in before tables were
    /// authored, and an authored one reads back as one.
    #[test]
    fn where_the_rows_are_round_trips_through_json() {
        let stored = r#"{"columns": [], "rows": {"path": "t.csv", "content_hash": null}}"#;
        let read: TableSource<FileOnDisk> = serde_json::from_str(stored).unwrap();
        assert!(matches!(read.rows, RowsLocation::Csv(_)));

        let authored = TableSource::<FileOnDisk> {
            columns: columns(
                "x
1
",
            ),
            rows: RowsLocation::Authored {
                table: TableId::from_raw(3),
                columns: vec![ColumnId::from_raw(4)],
            },
        };
        let json = serde_json::to_string(&authored).unwrap();
        assert_eq!(
            serde_json::from_str::<TableSource<FileOnDisk>>(&json).unwrap(),
            authored
        );
    }

    #[test]
    fn reading_a_csv_file_proposes_its_schema_and_hashes_its_rows() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("words.csv");
        std::fs::write(&path, "word,weight\nstar,3\n").unwrap();
        assert!(TableSource::<FileOnDisk>::recognizes(&path));
        let source = TableSource::<FileOnDisk>::read(&path).unwrap();
        assert_eq!(source.columns.len(), 2);
        assert!(matches!(
            source.rows,
            RowsLocation::Csv(FileOnDisk {
                content_hash: Some(_),
                ..
            })
        ));
    }
}
