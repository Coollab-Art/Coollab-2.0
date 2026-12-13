//! An ISF as a scene: its source, which a library entry, a project's copy and
//! an import hold, how it is read beside its file, and the graph of its own it
//! builds, which the compiler compiles (`208-Project Assets.md`).

use crate::compile::{InputApplication, IsfParameters, ParsedStages, add_isf_nodes};
use crate::function::add_isf_functions;
use crate::interface::interface_of;
use crate::parse_isf;
use compiler::BoundSlots;
use compiler::hir_graph::HirGraph;
use runtime::operations::image_file_extensions;
use scene_format::{EntryDeclaration, EntryMetadata, FileFormat, FileOnDisk, ReadBy, SceneFormat};
use serde::{Deserialize, Serialize};
use slots::Interface;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use tasks::TaskContext;
use utils::{Error, OptionExt, Result, ResultExt, without_bom};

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
            Ok(vertex) => Some(without_bom(&vertex).to_owned()),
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

impl FileFormat for IsfSource<FileOnDisk> {
    fn extensions() -> Vec<&'static str> {
        vec!["fs"]
    }

    /// The vertex shader beside it, and the images it IMPORTs.
    fn reads() -> Vec<(&'static str, ReadBy)> {
        std::iter::once(("vs", ReadBy::TheFileBeside))
            .chain(
                (image_file_extensions().into_iter())
                    .map(|extension| (extension, ReadBy::AnyFileOfItsLibrary)),
            )
            .collect()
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

    /// Its header's `CATEGORIES` and `DESCRIPTION`.
    fn declaration(&self) -> Result<EntryDeclaration> {
        let header = parse_isf(&self.fragment)?.header;
        Ok(EntryDeclaration {
            metadata: EntryMetadata {
                categories: header.CATEGORIES.into_iter().collect(),
                keywords: BTreeSet::new(),
                description: header
                    .DESCRIPTION
                    .filter(|description| !description.is_empty()),
            },
            ..EntryDeclaration::default()
        })
    }
}

impl SceneFormat for IsfSource<FileOnDisk> {
    fn interface(&self) -> Result<(Interface, Vec<Error>)> {
        let isf = parse_isf(&self.fragment)?;
        let stages = ParsedStages::parse(&isf, self.vertex.as_deref())?;
        Ok((interface_of(&isf, &stages)?.0, isf.warnings))
    }

    /// `scene_name` labels its passes. Its `PERSISTENT` buffers' states are
    /// named after their TARGET alone. Its passes' shaders compile in
    /// parallel, each on a slice of `task`: what they bind is reflected out
    /// of them.
    async fn build_graph(
        &self,
        scene_name: &str,
        bound: &BoundSlots,
        task: &TaskContext,
    ) -> Result<(HirGraph, Vec<Error>)> {
        let isf = parse_isf(&self.fragment)?;
        let stages = ParsedStages::parse(&isf, self.vertex.as_deref())?;
        let (interface, isf_names) = interface_of(&isf, &stages)?;
        let mut graph = HirGraph::new();
        // Parameter `i` reads the interface's `i`th input, which a call passes as
        // its `i`th argument; the shader reads an ISF input by its ISF name, the
        // passes and the builtins a role by its role.
        let (inputs, roles) = graph.declare_parameters(&interface.inputs, &bound.types)?;
        let applications = (isf_names.iter().zip(&interface.inputs))
            .map(|(name, slot)| {
                let contract = &slot.contract;
                let application = InputApplication {
                    kind: contract.input_kind(),
                    applied: contract.applied_at(&bound.types),
                };
                (name.clone(), application)
            })
            .collect();
        let parameters = IsfParameters {
            inputs: isf_names.into_iter().zip(inputs).collect(),
            roles,
            applications,
        };
        if stages.is_a_function() {
            let (output, warnings) = add_isf_functions(
                task,
                &mut graph,
                stages,
                &isf,
                &self.files,
                scene_name,
                &parameters,
            )
            .await?;
            let output_slot =
                (interface.outputs.first()).internal_context("an ISF outputs its image")?;
            graph.add_output(output_slot.contract.id.as_str(), output);
            return Ok((graph, warnings));
        }
        let (image, warnings) = add_isf_nodes(
            task,
            &mut graph,
            &isf,
            stages,
            &self.files,
            scene_name,
            &parameters,
        )
        .await?;
        graph.set_output(image);
        Ok((graph, warnings))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use compiler::ir::{HirStored, HirValueFunction, UpdateRate, ValueFunctionType};
    use compiler::pin::{InputPinGroup, IntoOutputPin, OutputPin, PinType, TypedAtConstruction};
    use compiler::{
        CodeEnvironment, CompileDebugOptions, compile_unit,
        plug_unwired_value_inputs_with_stored_reads,
    };
    use runtime::operations::Executable;
    use runtime::operations::prelude::{DataType, Operation};
    use runtime::{NodeId, ValueKey};
    use scene_format::{Scene, SceneHashes, SceneId};
    use shader_utils::NAGA_STACK_SIZE;
    use slots::{
        Application, Arriving, Carrier, Dimension, Encoding, Form, PlugEnd, PlugInto, SlotId,
        SlotPath, SlotType, ValueType,
    };
    use std::sync::Arc;
    use tasks::{Config, Tasks};

    #[test]
    fn its_categories_and_description_come_from_its_header() {
        let isf = IsfSource {
            fragment:
                r#"/*{ "DESCRIPTION": "Softens", "CATEGORIES": ["Blur", "Stylize"], "INPUTS": [] }*/
void main() { gl_FragColor = vec4(1.0); }"#
                    .to_owned(),
            vertex: None,
            files: BTreeMap::new(),
        };
        let metadata = isf.declaration().unwrap().metadata;
        assert_eq!(
            metadata.categories,
            BTreeSet::from(["Blur".to_owned(), "Stylize".to_owned()])
        );
        assert_eq!(metadata.description.as_deref(), Some("Softens"));
    }

    /// Compiled as the app compiles it: placed in a graph showing its image, its graph built in
    /// a task, on workers with the stack naga needs, then compiled by the compiler. With what
    /// building its graph warned about.
    fn compile(isf: &IsfSource<FileOnDisk>) -> Result<(Executable, Vec<Error>)> {
        compile_wired(isf, None)
    }

    /// What adds to a graph the producer wired into an input.
    type Wire = fn(&mut HirGraph) -> OutputPin<TypedAtConstruction>;

    /// [`compile`], what `wired` adds wired into the input of its id, the placement bound to it.
    fn compile_wired(
        isf: &IsfSource<FileOnDisk>,
        wired: Option<(&'static str, Wire)>,
    ) -> Result<(Executable, Vec<Error>)> {
        let tasks = Tasks::new(Config {
            worker_stack_size: Some(NAGA_STACK_SIZE),
            ..Config::default()
        })?;
        let isf = isf.clone();
        let compiled = tasks.run_and_wait("compile", move |task| async move {
            let mut graph = HirGraph::new();
            let wired = wired.map(|(input, wire)| (SlotId::new(input).unwrap(), wire(&mut graph)));
            let arriving = |id: &SlotId| {
                let (input, producer) = wired.as_ref()?;
                let PinType::ValueFunction(function) = producer.pin_type() else {
                    panic!("a function is wired");
                };
                (input == id).then(|| Arriving {
                    slot_type: SlotType::Leaf(function.leaf_type()),
                    encoding: Some(function.encoding),
                    conversion: None,
                })
            };
            let (interface, _) = isf.interface()?;
            let bound = BoundSlots::of_types(interface.placement(None, arriving)?.bound_types);
            let (_, warnings) = isf.build_graph("a.fs", &bound, &task).await?;
            let scene = Scene::from_source(
                SceneId::from_raw(1),
                "a.fs",
                SceneHashes::of_whole_source(1),
                isf,
            );
            let (mut placed, _) = scene.place("a", &bound, UpdateRate::EveryFrame)?;
            if let Some((input, producer)) = wired {
                placed.input_pin(input.as_str())?.connect(producer)?;
            }
            // Each input nothing is wired into reads its value from the store.
            plug_unwired_value_inputs_with_stored_reads(&mut graph, &mut placed, |pin| {
                let key = ValueKey::UnwiredNodeInput {
                    scene: SceneId::from_raw(1),
                    node: NodeId::new(0, 1),
                    slot: SlotPath::of_slot(SlotId::new(pin)?),
                };
                Ok((key, None))
            })?;
            let placed = graph.add_node(placed).output_pin()?;
            let mut image = HirStored::at_render_size(DataType::COLOR_IMAGE)?;
            image.image.connect(placed)?;
            let image = graph.add_node(image);
            graph.set_output(image);
            let executable = compile_unit(Box::new(graph), CompileDebugOptions::current(), &task)
                .await?
                .executable;
            Ok((Arc::unwrap_or_clone(executable), warnings))
        });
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

    /// Whether the ISF `fragment` is a function of a position, once it compiled.
    fn is_a_function_and_compiles(fragment: &str) -> bool {
        let folder = tempfile::tempdir().unwrap();
        let isf = IsfSource::read_beside(folder.path(), "a.fs", fragment).unwrap();
        compile(&isf).unwrap();
        let parsed = parse_isf(fragment).unwrap();
        ParsedStages::parse(&parsed, None).unwrap().is_a_function()
    }

    /// A read no read function expresses samples the image's own texture, bound to what is wired
    /// in - here a buffer -: the ISF stays a function, its other reads of the image through its
    /// read functions.
    #[test]
    fn an_isf_gathering_texels_is_a_function() {
        const GATHERING: &str = r#"/*{ "PASSES": [{ "TARGET": "first" }, {}] }*/
void main() {
    if (PASSINDEX == 0) {
        gl_FragColor = vec4(isf_FragNormCoord, 0., 1.);
    } else {
        gl_FragColor = IMG_THIS_PIXEL(first) + textureGather(first, isf_FragNormCoord, 1)
            + textureGatherOffset(first, isf_FragNormCoord, ivec2(1, 0));
    }
}"#;
        assert!(is_a_function_and_compiles(GATHERING));
    }

    /// An audio input is read through its read functions as an image input is, its size too.
    #[test]
    fn an_audio_isf_is_a_function() {
        const AUDIO: &str = r#"/*{ "INPUTS": [
    { "NAME": "wave", "TYPE": "audio" },
    { "NAME": "spectrum", "TYPE": "audioFFT", "MAX": 64 }
] }*/
void main() {
    vec2 size = IMG_SIZE(wave);
    gl_FragColor = IMG_NORM_PIXEL(wave, isf_FragNormCoord) + IMG_PIXEL(spectrum, size * 0.5);
}"#;
        assert!(is_a_function_and_compiles(AUDIO));
    }

    /// A sampler the rewrite cannot follow - passed to an overloaded function - still names one
    /// image: every read of it reads that image's texture, bound to what is wired in - here a
    /// buffer.
    #[test]
    fn an_isf_whose_sampler_cannot_be_followed_is_a_function() {
        const OVERLOADED: &str = r#"/*{ "PASSES": [{ "TARGET": "first" }, {}] }*/
vec4 read(sampler2D image, vec2 uv) { return texture2D(image, uv); }
vec4 read(sampler2D image, vec3 uv) { return texture2D(image, uv.xy); }
void main() {
    gl_FragColor = PASSINDEX == 0 ? vec4(1.) : read(first, isf_FragNormCoord);
}"#;
        assert!(is_a_function_and_compiles(OVERLOADED));
    }

    /// An ISF with a vertex shader of its own renders an image, its gather reading the texture of
    /// the buffer it reads, bound beside its read functions.
    #[test]
    fn an_isf_with_a_vertex_shader_is_a_pass() {
        const GATHERING: &str = r#"/*{ "PASSES": [{ "TARGET": "first" }, {}] }*/
void main() {
    if (PASSINDEX == 0) {
        gl_FragColor = vec4(isf_FragNormCoord, 0., 1.);
    } else {
        gl_FragColor = IMG_THIS_PIXEL(first) + textureGather(first, isf_FragNormCoord, 1);
    }
}"#;
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(
            folder.path().join("a.vs"),
            "void main() { isf_vertShaderInit(); }",
        )
        .unwrap();
        let isf = IsfSource::read_beside(folder.path(), "a.fs", GATHERING).unwrap();
        compile(&isf).unwrap();
        let parsed = parse_isf(GATHERING).unwrap();
        let stages = ParsedStages::parse(&parsed, isf.vertex.as_deref()).unwrap();
        assert!(!stages.is_a_function());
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

    /// What a pass renders is in the encoding of its buffer, which the
    /// compiler reads along the wires: a pass reading another's buffer, or a
    /// buffer no pass wrote yet, gets no conversion checked at runtime.
    #[test]
    fn a_pass_reading_another_pass_buffer_is_not_converted() {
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
        let folder = tempfile::tempdir().unwrap();
        let isf = IsfSource::read_beside(folder.path(), "a.fs", CHAIN).unwrap();
        let (executable, _) = compile(&isf).unwrap();
        assert!(
            !executable
                .entry_function()
                .code
                .operations
                .iter()
                .any(|operation| matches!(operation, Operation::ConvertImage(convert) if convert.also_accepted.is_some()))
        );
    }

    /// An IMPORTED image's encoding is known only once its file is decoded
    /// (a 16-bit PNG, an HDR): it is converted to what the shader samples
    /// inside the ISF's own unit, which no caller sees.
    #[test]
    fn an_imported_image_is_converted_inside_the_isf() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("category");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(root.path().join("noise.png"), "png").unwrap();
        let isf = IsfSource::read_beside(&folder, "a.fs", IMPORTING).unwrap();
        let (executable, _) = compile(&isf).unwrap();
        assert!(
            executable
                .entry_function()
                .code
                .operations
                .iter()
                .any(|operation| matches!(operation, Operation::ConvertImage(_)))
        );
    }

    /// A generator reading its `offset` into the colour it shades.
    const OFFSET: &str = r#"/*{ "INPUTS": [{ "NAME": "offset", "TYPE": "float", "DEFAULT": 0.25 }] }*/
void main() { gl_FragColor = vec4(isf_FragNormCoord, offset, 1.0); }"#;

    fn offset_isf() -> IsfSource<FileOnDisk> {
        let folder = tempfile::tempdir().unwrap();
        IsfSource::read_beside(folder.path(), "a.fs", OFFSET).unwrap()
    }

    /// A HirValueFunction of `wgsl`'s `main`, of no input, computing a Number in `form`.
    fn number_function(
        graph: &mut HirGraph,
        wgsl: &str,
        form: Form,
    ) -> OutputPin<TypedAtConstruction> {
        let computed = ValueFunctionType {
            encoding: Encoding::Number.into(),
            form,
        };
        let function =
            HirValueFunction::new(wgsl, "main", computed, Vec::new(), CodeEnvironment::none())
                .unwrap();
        graph.add_node(function).into_output_pin()
    }

    /// A number computed by code, of no point - a Sine - wired into an ISF's float is called by
    /// the function the ISF is, which reads its value.
    #[test]
    fn a_single_value_of_code_into_an_isf_s_float_is_called() {
        let isf = offset_isf();
        let (interface, _) = isf.interface().unwrap();
        let offset = &interface.inputs[0].contract;
        assert_eq!(offset.leaf().unwrap().carrier(), Carrier::Code);
        compile_wired(&isf, Some(("offset", sine))).unwrap();
    }

    /// A Sine: a number computed by code, of no point.
    fn sine(graph: &mut HirGraph) -> OutputPin<TypedAtConstruction> {
        number_function(
            graph,
            "fn main() -> f32 { return 0.5 + 0.5 * sin(2.0); }",
            Form::Value,
        )
    }

    /// A noise: a number computed by code, a function of a 2D position.
    fn noise(graph: &mut HirGraph) -> OutputPin<TypedAtConstruction> {
        number_function(
            graph,
            "fn main(position: vec2f) -> f32 { return fract(sin(dot(position, vec2f(12.9, 78.2))) * 43758.5); }",
            Form::FUNCTION_OF_A_POSITION_2D,
        )
    }

    /// A noise, a function of a 2D position, wired into an ISF's float is lifted: read at the
    /// point the ISF is evaluated at.
    #[test]
    fn a_noise_into_an_isf_s_float_is_lifted() {
        let isf = offset_isf();
        let (interface, _) = isf.interface().unwrap();
        let noise = SlotType::function_of_a_position_2d(ValueType::Number);
        assert_eq!(
            interface.inputs[0]
                .contract
                .application_of(&noise, Dimension::Two),
            Application::Lifted
        );
        compile_wired(&isf, Some(("offset", self::noise))).unwrap();
    }

    /// Unwired, an ISF's float reads its value from the store, as a uniform: it is edited
    /// without a recompile.
    #[test]
    fn an_unwired_isf_float_reads_its_uniform() {
        let (executable, _) = compile(&offset_isf()).unwrap();
        let reads = executable.stored_reads().unwrap();
        assert!(reads.iter().any(|read| matches!(&read.key,
            ValueKey::UnwiredNodeInput { slot, .. } if *slot == SlotPath::of_slot(SlotId::new("offset").unwrap()))));
    }

    /// A generator with a vertex shader of its own: its vertex stage scales the quad by `scale`,
    /// its fragment stage shades with `offset`.
    fn with_a_vertex_shader() -> IsfSource<FileOnDisk> {
        const FRAGMENT: &str = r#"/*{ "INPUTS": [
    { "NAME": "offset", "TYPE": "float", "DEFAULT": 0.25 },
    { "NAME": "scale", "TYPE": "float", "DEFAULT": 1.0 }
] }*/
void main() { gl_FragColor = vec4(isf_FragNormCoord, offset, 1.0); }"#;
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(
            folder.path().join("a.vs"),
            "void main() { isf_vertShaderInit(); gl_Position.xy *= scale; }",
        )
        .unwrap();
        IsfSource::read_beside(folder.path(), "a.fs", FRAGMENT).unwrap()
    }

    /// A Sine into a float the fragment stage of an ISF's own pass reads is called there; the
    /// vertex stage reads its unwired float from the store.
    #[test]
    fn a_sine_into_a_float_a_pass_s_fragment_stage_reads_is_called() {
        compile_wired(&with_a_vertex_shader(), Some(("offset", sine))).unwrap();
    }

    /// A Sine into a float the vertex stage of an ISF's own pass reads is called there; the
    /// fragment stage reads its unwired float from the store.
    #[test]
    fn a_sine_into_a_float_a_pass_s_vertex_stage_reads_is_called() {
        compile_wired(&with_a_vertex_shader(), Some(("scale", sine))).unwrap();
    }

    /// A noise into a float the fragment stage of an ISF's own pass reads is lifted: read at each
    /// pixel.
    #[test]
    fn a_noise_into_a_float_a_pass_s_fragment_stage_reads_is_lifted() {
        compile_wired(&with_a_vertex_shader(), Some(("offset", noise))).unwrap();
    }

    /// A noise into a float the vertex stage of an ISF's own pass reads does not plug: a vertex is
    /// at no point of it.
    #[test]
    fn a_noise_into_a_float_a_pass_s_vertex_stage_reads_does_not_plug() {
        let (interface, _) = with_a_vertex_shader().interface().unwrap();
        let noise = SlotType::function_of_a_position_2d(ValueType::Number);
        let scale = SlotPath::of_slot(SlotId::new("scale").unwrap());
        let plugged = interface.plug_into(&scale, "scale", PlugEnd::new(&noise), None, |_| None);
        assert!(matches!(plugged, PlugInto::Refused { .. }));
    }

    #[test]
    fn a_missing_imported_image_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        assert!(IsfSource::read_beside(folder.path(), "a.fs", IMPORTING).is_err());
    }
}
