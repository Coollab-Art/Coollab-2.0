//! An ISF as a scene: its source, which a library entry, a project's copy and
//! an import hold, how it is read beside its file, and how it compiles to a
//! module of its own (`208-Project Assets.md`).

use crate::compile::{add_isf_nodes, base_name_of, signature_of};
use crate::parse_isf;
use compiler::Signature;
use compiler::ir::{DtnGraphInputDyn, IrGraph, codegen};
use runtime::operations::Module;
use scene_format::{FileOnDisk, SceneFormat};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use utils::{Error, OptionExt, Result, ResultExt, user_error};

/// An ISF's code - its fragment shader, and the vertex shader found beside
/// it - and the images it IMPORTS, by the `PATH` it writes, each located as
/// its holder locates them.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct IsfSource<Location> {
    pub fragment: String,
    pub vertex: Option<String>,
    pub files: BTreeMap<String, Location>,
}

impl<Location> IsfSource<Location> {
    /// Each file it reads, by name.
    pub fn files_by_name(&self) -> impl Iterator<Item = (&str, &Location)> {
        self.files
            .iter()
            .map(|(name, location)| (name.as_str(), location))
    }

    /// The same source, each file located where `locate` says from its name
    /// and where it is located now.
    pub fn try_map_files<To, E>(
        &self,
        mut locate: impl FnMut(&str, &Location) -> std::result::Result<To, E>,
    ) -> std::result::Result<IsfSource<To>, E> {
        let files = self
            .files
            .iter()
            .map(|(name, location)| Ok((name.clone(), locate(name, location)?)))
            .collect::<std::result::Result<_, E>>()?;
        Ok(IsfSource {
            fragment: self.fragment.clone(),
            vertex: self.vertex.clone(),
            files,
        })
    }
}

impl IsfSource<FileOnDisk> {
    /// The ISF `fragment`, named `file_name`, with the files it reads found
    /// beside it in `folder` and hashed: the `<base name>.vs`, and its
    /// IMPORTED images, which must exist there. What reading a file does, for
    /// a caller holding the text.
    // TODO(Web) a browser build gets an ISF's sibling files from wherever it
    // gets the library from, not from disk.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(
            clippy::disallowed_methods,
            reason = "reading from disk is the TODO(Web) above"
        )
    )]
    pub fn read_beside(folder: &Path, file_name: &str, fragment: &str) -> Result<Self> {
        let isf = parse_isf(fragment)?;
        let vertex_path = folder.join(format!("{}.vs", base_name_of(file_name)));
        let vertex = match std::fs::read_to_string(&vertex_path) {
            Ok(vertex) => Some(vertex),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                return Err(Error::from(error).context(format!(
                    "could not read the vertex shader '{}'",
                    vertex_path.display()
                )));
            }
        };
        let mut files = BTreeMap::new();
        for (name, image) in isf.meta.IMPORTED.iter().flatten() {
            let path = folder.join(&image.PATH);
            if !path.is_file() {
                return Err(user_error!(
                    "IMPORTED image '{name}': file '{}' not found next to the shader, in '{}'",
                    image.PATH,
                    folder.display()
                )
                .fix("put the image there, or fix its PATH"));
            }
            files.insert(image.PATH.clone(), FileOnDisk::hashed(path)?);
        }
        Ok(Self {
            fragment: fragment.to_owned(),
            vertex,
            files,
        })
    }
}

impl SceneFormat for IsfSource<FileOnDisk> {
    fn recognizes(path: &Path) -> bool {
        utils::extension_lowercase(path).as_deref() == Some("fs")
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
        let fragment = std::fs::read_to_string(path)
            .with_context(|| format!("could not read '{}'", path.display()))?;
        let file_name = path
            .file_name()
            .with_internal_context(|| format!("'{}' has no name", path.display()))?
            .to_string_lossy();
        let folder = path
            .parent()
            .with_internal_context(|| format!("'{}' is in no folder", path.display()))?;
        Self::read_beside(folder, &file_name, &fragment)
    }

    fn signature(&self, _id_scope: &str) -> Result<(Signature, Vec<Error>)> {
        let isf = parse_isf(&self.fragment)?;
        Ok((signature_of(&isf)?, isf.warnings))
    }

    /// `id_scope` is the file's name: its builtins' variables are named after
    /// it, so scenes of one name share their variables across a module. Its
    /// `PERSISTENT` buffers' states are named after their TARGET alone, each
    /// call keeping its own.
    fn compile(&self, id_scope: &str) -> Result<Module> {
        let isf = parse_isf(&self.fragment)?;
        let signature = signature_of(&isf)?;
        let mut graph = IrGraph::new();
        // Slot `i` reads the signature's `i`th input, which a call passes as
        // its `i`th argument.
        let input_producers: HashMap<_, _> = signature
            .inputs
            .iter()
            .enumerate()
            .map(|(slot, pin)| {
                let producer = graph.add_node(DtnGraphInputDyn::new(slot, pin.data_type()));
                (pin.name.clone(), producer)
            })
            .collect();
        let image = add_isf_nodes(&mut graph, &isf, self, id_scope, &input_producers)?;
        graph.set_output(image);
        codegen(&graph)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IMPORTING: &str = r#"/*{ "IMPORTED": { "noise": { "PATH": "../noise.png" } } }*/
void main() { gl_FragColor = IMG_THIS_PIXEL(noise); }"#;

    #[test]
    fn the_vertex_shader_and_imported_images_are_found_beside_the_shader() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("category");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("a.vs"), "vertex").unwrap();
        std::fs::write(root.path().join("noise.png"), "png").unwrap();

        let isf = IsfSource::read_beside(&folder, "a.fs", IMPORTING).unwrap();
        assert_eq!(isf.vertex.as_deref(), Some("vertex"));
        let noise = &isf.files["../noise.png"];
        assert!(noise.path.is_file());
        assert!(noise.content_hash.is_some());
    }

    /// Two passes rendering into one persistent buffer: the first feeds the
    /// second this frame, and only the second writes the buffer's state.
    #[test]
    fn two_passes_into_one_persistent_buffer_compile() {
        const TWO_PASSES: &str = r#"/*{ "PASSES": [
    { "TARGET": "trail", "PERSISTENT": true },
    { "TARGET": "trail", "PERSISTENT": true },
    {}
] }*/
void main() { gl_FragColor = IMG_THIS_PIXEL(trail) + vec4(0.1); }"#;
        let folder = tempfile::tempdir().unwrap();
        let isf = IsfSource::read_beside(folder.path(), "a.fs", TWO_PASSES).unwrap();
        isf.compile("a.fs").unwrap();
    }

    #[test]
    fn a_missing_imported_image_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        assert!(IsfSource::read_beside(folder.path(), "a.fs", IMPORTING).is_err());
    }
}
