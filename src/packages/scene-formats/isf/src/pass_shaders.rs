use super::shader_code::BuiltShaderCode;
use glsl_utils::{GLSL_VERSION, glsl_to_naga_module};
use std::sync::Arc;
use tasks::TaskContext;
use utils::Result;

/// What each of an ISF's passes needs compiled - its compile, its module:
/// a fragment shader per pass, and a vertex shader per pass or one they
/// share.
pub(super) struct Passes<T> {
    pub fragment: Vec<T>,
    pub vertex: VertexShaders<T>,
}

pub(super) enum VertexShaders<T> {
    /// The default vertex shader, the same for every pass.
    Shared(Box<T>),
    /// A custom vertex shader, compiled per pass: it may read PASSINDEX or
    /// RENDERSIZE.
    PerPass(Vec<T>),
}

pub(super) type CompiledPasses = Passes<naga::Module>;

impl<T> Passes<T> {
    /// In pass order, stopping at the first error.
    fn try_map<U>(self, mut transform: impl FnMut(T) -> Result<U>) -> Result<Passes<U>> {
        Ok(Passes {
            fragment: self
                .fragment
                .into_iter()
                .map(&mut transform)
                .collect::<Result<_>>()?,
            vertex: match self.vertex {
                VertexShaders::Shared(shader) => {
                    VertexShaders::Shared(Box::new(transform(*shader)?))
                }
                VertexShaders::PerPass(shaders) => VertexShaders::PerPass(
                    shaders.into_iter().map(transform).collect::<Result<_>>()?,
                ),
            },
        })
    }

    fn map<U>(self, mut transform: impl FnMut(T) -> U) -> Passes<U> {
        Passes {
            fragment: self.fragment.into_iter().map(&mut transform).collect(),
            vertex: match self.vertex {
                VertexShaders::Shared(shader) => {
                    VertexShaders::Shared(Box::new(transform(*shader)))
                }
                VertexShaders::PerPass(shaders) => {
                    VertexShaders::PerPass(shaders.into_iter().map(transform).collect())
                }
            },
        }
    }
}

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
                .map(|pass_index| {
                    let mut defines = naga::FastHashMap::default();
                    defines.insert("PASSINDEX".to_owned(), pass_index.to_string());
                    defines.insert("__VERSION__".to_owned(), GLSL_VERSION.to_string());
                    defines.insert(
                        "RENDERSIZE".to_owned(),
                        per_pass_render_size_field[pass_index].clone(),
                    );
                    ShaderCompile {
                        code: code.clone(),
                        stage,
                        defines,
                    }
                })
                .collect()
        };

        Passes {
            fragment: per_pass(&shader_code.fragment, naga::ShaderStage::Fragment),
            vertex: if shader_code.has_custom_vertex_shader {
                VertexShaders::PerPass(per_pass(&shader_code.vertex, naga::ShaderStage::Vertex))
            } else {
                VertexShaders::Shared(Box::new(ShaderCompile {
                    code: shader_code.vertex.as_str().into(),
                    stage: naga::ShaderStage::Vertex,
                    defines: naga::FastHashMap::default(),
                }))
            },
        }
    }

    /// One after the other, on this thread.
    pub(super) fn run_here(self) -> Result<CompiledPasses> {
        self.try_map(ShaderCompile::run)
    }

    /// Each on a Cpu slice of `task`, all started at once, then awaited in
    /// pass order: the first to fail, in that order, is the error.
    pub(super) async fn run_in_slices(self, task: &TaskContext) -> Result<CompiledPasses> {
        let started = self.map(|compile| task.cpu(move || compile.run()));
        let mut fragment = Vec::with_capacity(started.fragment.len());
        for slice in started.fragment {
            fragment.push(slice.await??);
        }
        let vertex = match started.vertex {
            VertexShaders::Shared(slice) => VertexShaders::Shared(Box::new(slice.await??)),
            VertexShaders::PerPass(slices) => {
                let mut modules = Vec::with_capacity(slices.len());
                for slice in slices {
                    modules.push(slice.await??);
                }
                VertexShaders::PerPass(modules)
            }
        };
        Ok(Passes { fragment, vertex })
    }
}
