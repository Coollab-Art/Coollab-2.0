//! The files of WGSL code an entry declares in json5: a particle rule's, a Brick's. A ```json5
//! block declaring the entry, a ```wgsl block of its code, and optionally a ```md block
//! documenting it (`utils::DOC_BLOCK_LANGUAGE`), nothing outside them. Each block is parsed on
//! its file's lines, so the errors of json5 and naga name the file's.

use scene_format::{EntryDeclaration, EntryMetadata};
use serde::de::DeserializeOwned;
use slots::EntryId;
use utils::{Result, ResultExt, parse_code_file};

#[derive(Clone)]
pub(crate) struct DeclaredCode<Declaration> {
    pub declaration: Declaration,
    /// The ```md block: what it does, for whoever places it.
    pub description: Option<String>,
    /// The ```wgsl block, on its file's lines.
    pub wgsl: String,
}

pub(crate) fn read_declared_code<Declaration: DeserializeOwned>(
    text: &str,
) -> Result<DeclaredCode<Declaration>> {
    let file = parse_code_file(text, ["json5", "wgsl"])?;
    let [json5_block, wgsl_block] = file.blocks;
    let declaration = json5::from_str(&json5_block.code_on_its_file_lines())
        .context("reading the json5 block")?;
    Ok(DeclaredCode {
        declaration,
        description: file.doc.map(|block| block.code.to_owned()),
        wgsl: wgsl_block.code_on_its_file_lines(),
    })
}

/// The keys every declaration lists of its entry, each declaration holding them flat - serde's
/// `flatten` refuses `deny_unknown_fields`.
pub(crate) struct EntryKeys<'a> {
    pub id: Option<&'a EntryId>,
    pub name: Option<&'a str>,
    pub categories: &'a [String],
    pub keywords: &'a [String],
}

/// A declaration listing its entry's `id`, `name`, `categories` and `keywords`.
pub(crate) trait DeclaresEntry {
    fn entry_keys(&self) -> EntryKeys<'_>;
}

impl<Declaration: DeclaresEntry> DeclaredCode<Declaration> {
    /// What it declares of its entry: the keys its declaration lists, its description.
    pub fn entry_declaration(&self) -> EntryDeclaration {
        let keys = self.declaration.entry_keys();
        EntryDeclaration {
            id: keys.id.cloned(),
            name: keys.name.map(str::to_owned),
            metadata: EntryMetadata {
                categories: keys.categories.iter().cloned().collect(),
                keywords: keys.keywords.iter().cloned().collect(),
                description: self.description.clone(),
            },
        }
    }
}
