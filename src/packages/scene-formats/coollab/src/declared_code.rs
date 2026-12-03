//! The files of WGSL code an entry declares in json5: a particle rule's, a Brick's. A ```json5
//! block declaring the entry, a ```wgsl block of its code, and optionally a ```md block
//! documenting it (`utils::DOC_BLOCK_LANGUAGE`), nothing outside them. Each block is parsed on
//! its file's lines, so the errors of json5 and naga name the file's.

use scene_format::{EntryDeclaration, EntryMetadata, verify_entry_id};
use serde::de::DeserializeOwned;
use utils::{Result, ResultExt, parse_code_file};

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

/// A declaration listing its entry's `id`, `name`, `categories` and `keywords`.
pub(crate) trait DeclaresEntry {
    fn id(&self) -> Option<&str>;
    fn name(&self) -> Option<&str>;
    fn categories(&self) -> &[String];
    fn keywords(&self) -> &[String];
}

impl<Declaration: DeclaresEntry> DeclaredCode<Declaration> {
    /// What it declares of its entry: the `id`, `name`, `categories` and `keywords` its
    /// declaration lists, its description. A user error for an id no entry can have.
    pub fn entry_declaration(&self) -> Result<EntryDeclaration> {
        if let Some(id) = self.declaration.id() {
            verify_entry_id(id).context("in the json5 block")?;
        }
        Ok(EntryDeclaration {
            id: self.declaration.id().map(str::to_owned),
            name: self.declaration.name().map(str::to_owned),
            metadata: EntryMetadata {
                categories: self.declaration.categories().iter().cloned().collect(),
                keywords: self.declaration.keywords().iter().cloned().collect(),
                description: self.description.clone(),
            },
        })
    }
}
