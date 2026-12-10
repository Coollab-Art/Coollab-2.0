use super::shader_code::BuiltShaderCode;
use shader_utils::{GLSL_VERSION, glsl_to_naga_module};
use std::sync::Arc;
use tasks::TaskContext;
use utils::Result;

/// What each of an ISF's passes needs compiled - its compile, its module: a fragment and a vertex
/// shader per pass, since either may read PASSINDEX or RENDERSIZE.
pub(super) struct Passes<T> {
    pub fragment: Vec<T>,
    pub vertex: Vec<T>,
}

pub(super) type CompiledPasses = Passes<naga::Module>;

/// One GLSL -> naga compile of a pass's shader.
pub(super) struct ShaderCompile {
    code: Arc<str>,
    stage: naga::ShaderStage,
    defines: naga::FastHashMap<String, String>,
}

impl ShaderCompile {
    fn run(self) -> Result<naga::Module> {
        glsl_to_naga_module(&self.code, self.stage, self.defines)
    }
}

impl Passes<ShaderCompile> {
    pub(super) fn of(
        shader_code: &BuiltShaderCode,
        pass_count: usize,
        per_pass_render_size_field: &[String],
    ) -> Self {
        let per_pass = |code: &str, stage: naga::ShaderStage| {
            let code: Arc<str> = code.into();
            (0..pass_count)
                .map(|pass_index| ShaderCompile {
                    code: code.clone(),
                    stage,
                    defines: isf_defines(pass_index, &per_pass_render_size_field[pass_index]),
                })
                .collect()
        };

        Passes {
            fragment: per_pass(&shader_code.fragment, naga::ShaderStage::Fragment),
            vertex: per_pass(&shader_code.vertex, naga::ShaderStage::Vertex),
        }
    }

    /// Each on a Cpu slice of `task`, all started at once, then awaited in
    /// pass order: the first to fail, in that order, is the error.
    pub(super) async fn run_in_slices(self, task: &TaskContext) -> Result<CompiledPasses> {
        let start = |compiles: Vec<ShaderCompile>| {
            (compiles.into_iter())
                .map(|compile| task.cpu(move || compile.run()))
                .collect::<Vec<_>>()
        };
        let (fragment, vertex) = (start(self.fragment), start(self.vertex));
        let mut fragment_modules = Vec::with_capacity(fragment.len());
        for slice in fragment {
            fragment_modules.push(slice.await??);
        }
        let mut vertex_modules = Vec::with_capacity(vertex.len());
        for slice in vertex {
            vertex_modules.push(slice.await??);
        }
        Ok(Passes {
            fragment: fragment_modules,
            vertex: vertex_modules,
        })
    }
}

/// The macros an ISF's code is compiled with, in its pass `pass_index`: `RENDERSIZE` reads the
/// uniform field `render_size_field`.
pub(super) fn isf_defines(
    pass_index: usize,
    render_size_field: &str,
) -> naga::FastHashMap<String, String> {
    naga::FastHashMap::from_iter([
        ("PASSINDEX".to_owned(), pass_index.to_string()),
        ("__VERSION__".to_owned(), GLSL_VERSION.to_string()),
        ("RENDERSIZE".to_owned(), render_size_field.to_owned()),
    ])
}
