//! An ISF as a scene: its source, which a library entry, a project's copy and
//! an import hold, how it is read beside its file, and how it compiles to a
//! module of its own (`208-Project Assets.md`).

use crate::compile::{IsfParameters, add_isf_nodes};
use crate::interface::interface_of;
use crate::parse_isf;
use compiler::declare_role_parameters;
use compiler::ir::{DtnParameterDyn, IrGraph, codegen};
use runtime::operations::Module;
use runtime::operations::prelude::DataType;
use scene_format::{FileOnDisk, SceneFormat};
use serde::{Deserialize, Serialize};
use slots::{Interface, Role};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use tasks::TaskContext;
use utils::{Error, OptionExt, Result, ResultExt};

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
    /// The ISF `fragment`, named `file_name` (an `.fs` file), with the files
    /// it reads found beside it in `folder` and hashed: the `.vs` of the same
    /// stem, and its IMPORTED images, which must exist there. What reading a
    /// file does, for a caller holding the text.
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
        let mut vertex_name = Path::new(file_name)
            .file_stem()
            .with_internal_context(|| format!("the ISF file name '{file_name}' has no stem"))?
            .to_owned();
        vertex_name.push(".vs");
        let vertex_path = folder.join(vertex_name);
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
        for (name, image) in isf.header.IMPORTED.iter().flatten() {
            let file = FileOnDisk::hashed(folder.join(&image.PATH))
                .with_context(|| {
                    format!(
                        "IMPORTED image '{name}' (its PATH is '{}', looked for in '{}')",
                        image.PATH,
                        folder.display()
                    )
                })
                .fix("put the image there, or fix its PATH")?;
            files.insert(image.PATH.clone(), file);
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

    fn interface(&self) -> Result<(Interface, Vec<Error>)> {
        let isf = parse_isf(&self.fragment)?;
        Ok((interface_of(&isf, self.vertex.as_deref())?.0, isf.warnings))
    }

    /// `id_scope` scopes its builtins' variables (`TIME`, `FRAMEINDEX`):
    /// scenes compiled with one share them. Its `PERSISTENT` buffers' states
    /// are named after their TARGET alone. Its passes' shaders compile in
    /// parallel, each on a slice of `task`.
    async fn compile(&self, id_scope: &str, task: &TaskContext) -> Result<(Module, Vec<Error>)> {
        let isf = parse_isf(&self.fragment)?;
        let (interface, isf_names) = interface_of(&isf, self.vertex.as_deref())?;
        let mut graph = IrGraph::new();
        // Parameter `i` reads the interface's `i`th input, which a call passes as
        // its `i`th argument; the shader reads it by its ISF name, the passes
        // and the builtins a role's by its role. Its roles come last.
        let mut input_producers = HashMap::new();
        let mut roles = Vec::new();
        for (index, (slot, isf_name)) in interface.inputs.iter().zip(isf_names).enumerate() {
            match isf_name {
                Some(isf_name) => {
                    let data_type = DataType::Slot(slot.contract.slot_type.clone());
                    let mut parameter = DtnParameterDyn::new(index, data_type);
                    parameter.role = slot.contract.role.clone();
                    input_producers.insert(isf_name, graph.add_node(parameter));
                }
                None => roles.push(
                    slot.contract
                        .role
                        .as_ref()
                        .and_then(Role::inherited)
                        .cloned()
                        .internal_context(
                            "an ISF input with no ISF name plays an inherited role",
                        )?,
                ),
            }
        }
        let first_role_index = interface.inputs.len() - roles.len();
        let role_producers = declare_role_parameters(&mut graph, &roles, first_role_index)?;
        let parameters = IsfParameters {
            inputs: input_producers,
            render_size: role_producers
                .render_size
                .internal_context("an ISF scene takes the render size")?,
            current_date: role_producers.current_date,
        };
        let (image, mut warnings) = add_isf_nodes(
            task,
            &mut graph,
            &isf,
            self.vertex.as_deref(),
            &self.files,
            id_scope,
            &parameters,
        )
        .await?;
        graph.set_output(image);
        let (module, codegen_warnings) = codegen(graph, task).await?;
        warnings.extend(codegen_warnings);
        Ok((module, warnings))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glsl_utils::NAGA_STACK_SIZE;
    use tasks::{Config, Tasks};

    /// Compiled as the app compiles it: in a task, on workers with the stack
    /// naga needs.
    fn compile(isf: &IsfSource<FileOnDisk>) -> Result<(Module, Vec<Error>)> {
        let tasks = Tasks::new(Config {
            worker_stack_size: Some(NAGA_STACK_SIZE),
            ..Config::default()
        })?;
        let isf = isf.clone();
        let compiled =
            tasks.run_and_wait(
                "compile",
                |task| async move { isf.compile("a.fs", &task).await },
            );
        tasks.shutdown();
        compiled
    }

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

    /// `recognizes` takes `.FS` as an ISF: its vertex shader is found all the same.
    #[test]
    fn the_vertex_shader_of_an_upper_case_fs_is_found() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("a.vs"), "vertex").unwrap();
        let isf = IsfSource::read_beside(folder.path(), "a.FS", "/*{}*/ void main() {}").unwrap();
        assert_eq!(isf.vertex.as_deref(), Some("vertex"));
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
        compile(&isf).unwrap();
    }

    fn compile_warnings(fragment: &str) -> Vec<Error> {
        let folder = tempfile::tempdir().unwrap();
        let isf = IsfSource::read_beside(folder.path(), "a.fs", fragment).unwrap();
        compile(&isf).unwrap().1
    }

    #[test]
    fn a_pass_reading_a_buffer_before_it_is_written_warns() {
        const READS_EARLY: &str = r#"/*{ "PASSES": [{ "TARGET": "late" }, {}] }*/
void main() { gl_FragColor = IMG_THIS_PIXEL(late); }"#;
        assert!(!compile_warnings(READS_EARLY).is_empty());
    }

    /// Each pass binds every buffer, but only reads those of its own branch.
    #[test]
    fn passes_reading_buffers_written_before_them_do_not_warn() {
        const CHAIN: &str = r#"/*{ "PASSES": [{ "TARGET": "first" }, { "TARGET": "second" }, {}] }*/
void main() {
    if (PASSINDEX == 0) {
        gl_FragColor = vec4(1.);
    } else if (PASSINDEX == 1) {
        gl_FragColor = IMG_THIS_PIXEL(first);
    } else {
        gl_FragColor = IMG_THIS_PIXEL(second);
    }
}"#;
        assert!(compile_warnings(CHAIN).is_empty());
    }

    #[test]
    fn a_missing_imported_image_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        assert!(IsfSource::read_beside(folder.path(), "a.fs", IMPORTING).is_err());
    }
}
