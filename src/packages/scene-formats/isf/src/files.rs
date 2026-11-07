use super::compile::base_name_of;
use super::parse::parse_isf;
use scene_format::ResolvedFile;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use utils::{Error, Result, user_error};

/// What an ISF reads besides its own source: its vertex shader, and where
/// each IMPORTED image loads from. A library finds them next to the file
/// ([`IsfFiles::read_beside`]); a project keeps its own, so its ISFs never
/// depend on where the library is (`208-Project Assets.md`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IsfFiles {
    pub vertex_shader: Option<String>,
    /// By `PATH`, as the ISF writes it.
    pub imported: BTreeMap<String, ResolvedFile>,
}

impl IsfFiles {
    /// `paths`, with no hash: for files whose bytes nobody hashed.
    pub fn unhashed(vertex_shader: Option<String>, paths: &BTreeMap<String, PathBuf>) -> Self {
        Self {
            vertex_shader,
            imported: ResolvedFile::unhashed(paths),
        }
    }

    /// The `<base name>.vs` next to the ISF named `isf_name` in `folder`, and
    /// where its IMPORTED images are, which must exist there: what reading
    /// finds, before anyone hashed them.
    // TODO(Web) a browser build gets an ISF's sibling files from wherever it
    // gets the library from, not from disk.
    #[allow(
        clippy::disallowed_methods,
        reason = "fires in the browser build only, where reading from disk is the TODO(Web) above"
    )]
    pub fn read_beside(
        folder: &Path,
        isf_name: &str,
        content: &str,
    ) -> Result<(Option<String>, BTreeMap<String, PathBuf>)> {
        let isf = parse_isf(content)?;
        let base_name = base_name_of(isf_name);
        let vertex_shader_path = folder.join(format!("{base_name}.vs"));
        let vertex_shader = match std::fs::read_to_string(&vertex_shader_path) {
            Ok(content) => Some(content),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                return Err(Error::from(error).context(format!(
                    "could not read the vertex shader '{}'",
                    vertex_shader_path.display()
                )));
            }
        };
        let mut imported = BTreeMap::new();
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
            imported.insert(image.PATH.clone(), path);
        }
        Ok((vertex_shader, imported))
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

        let (vertex_shader, imported) = IsfFiles::read_beside(&folder, "a.fs", IMPORTING).unwrap();
        assert_eq!(vertex_shader.as_deref(), Some("vertex"));
        assert!(imported["../noise.png"].is_file());
    }

    #[test]
    fn a_missing_imported_image_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        assert!(IsfFiles::read_beside(folder.path(), "a.fs", IMPORTING).is_err());
    }
}
