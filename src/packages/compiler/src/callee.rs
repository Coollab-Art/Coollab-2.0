//! What a compilation unit calls: a unit compiled on its own, once, in a task
//! of its own, and linked by whoever calls it - a scene a `DtnCall` places,
//! a gated container's body, a state's seed. A callee only builds
//! the DataNode it is: the compiler compiles it, through `compile_unit` like
//! every unit. See `231-Callees Compiled by the Compiler.md`.

use crate::compile::{compile_body, compile_unit, verify_signature};
use crate::data_graph::ErasedDataNode;
use derivative::Derivative;
use runtime::operations::Module;
use runtime::operations::prelude::DataType;
use slots::{InheritedRole, Role};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted, is_cancelled,
};
use utils::{Error, OptionExt, Result};

/// A unit compiled on its own: how its DataNode is built, and the cell its
/// first [`Self::start`] fills with what it compiles to, which every clone
/// shares. The compile's error is cached with it like its module, and read
/// by whoever links it.
#[derive(Clone, Derivative)]
#[derivative(Debug)]
pub struct Callee {
    /// What it is, for the task compiling it: "the scene 'trail.fs'".
    name: String,
    /// Identifies its compile across callees and builds: two callees of
    /// one key share one compile in flight, which goes on when the build
    /// that started it is superseded. `None` for a compile only its holder
    /// wants.
    key: Option<String>,
    #[derivative(Debug = "ignore")]
    build: Arc<BuildFn>,
    #[derivative(Debug(format_with = "debug_whether_compiled"))]
    compiled: Arc<OnceLock<Result<Compiled>>>,
    /// The roles of a body's parameters after the positional ones its
    /// container passes: the container forwards them from its own pins of
    /// those roles. Empty for any other callee, whose roles are pins of the
    /// `DtnCall` calling it.
    body_roles: Vec<InheritedRole>,
    /// What a body's container reads its outputs as (`compile_body`);
    /// `None` for any other callee, whose `DtnCall` reads them as they are.
    body_outputs: Option<Vec<DataType>>,
}

/// What a callee compiled to.
#[derive(Debug, Clone)]
pub struct Compiled {
    pub module: Arc<Module>,
    /// What built or compiled degraded (an ISF pass reading a buffer no pass wrote
    /// yet).
    pub warnings: Vec<Error>,
}

/// What building a callee returns: the DataNode it compiles, and what built
/// degraded (an ISF pass reading a buffer no pass wrote yet).
pub type BuildFuture<'a> =
    Pin<Box<dyn Future<Output = Result<(Box<dyn ErasedDataNode>, Vec<Error>)>> + Send + 'a>>;
type BuildFn = dyn for<'a> Fn(&'a TaskContext) -> BuildFuture<'a> + Send + Sync;

impl Callee {
    /// The unit `build` makes, built then compiled (`compile_unit`) in a task
    /// the first time a build reaching it starts it: `build` may be slow (a
    /// format compiling its shaders) and split its work into slices of the
    /// task. `name` says what it is, and heads the error of a compile that
    /// fails; `key`, when the unit depends only on it, shares the compile
    /// with every callee of the same key.
    pub fn new(
        name: impl Into<String>,
        key: Option<String>,
        build: impl for<'a> Fn(&'a TaskContext) -> BuildFuture<'a> + Send + Sync + 'static,
    ) -> Self {
        Self {
            name: name.into(),
            key,
            build: Arc::new(build),
            compiled: Arc::new(OnceLock::new()),
            body_roles: Vec::new(),
            body_outputs: None,
        }
    }

    /// `node` compiled as a scene of its own, unkeyed: a graph built in code
    /// and placed as a scene.
    pub fn compiling(name: impl Into<String>, node: impl ErasedDataNode + 'static) -> Self {
        let node: Arc<dyn ErasedDataNode> = Arc::new(node);
        Self::new(name, None, move |_| {
            let node = node.clone_box();
            Box::pin(async move { Ok((node, Vec::new())) })
        })
    }

    /// A gated container's body, `node`, held unexpanded: verified to take
    /// `parameters` (then parameters playing inherited roles, which its
    /// container forwards) and return `outputs` (`verify_signature`), then
    /// compiled as a unit of its own returning them (`compile_body`).
    pub(crate) fn body(
        name: impl Into<String>,
        node: Box<dyn ErasedDataNode>,
        parameters: Vec<DataType>,
        outputs: Vec<DataType>,
    ) -> Self {
        let body_roles = node
            .input_pins()
            .iter()
            .skip(parameters.len())
            .filter_map(|pin| pin.role().and_then(Role::inherited).cloned())
            .collect();
        let node: Arc<dyn ErasedDataNode> = node.into();
        let body_outputs = outputs.clone();
        let callee = Self::new(name, None, move |_| {
            let node = node.clone();
            let (parameters, outputs) = (parameters.clone(), outputs.clone());
            Box::pin(async move {
                verify_signature(node.as_ref(), &parameters, &outputs)?;
                Ok((node.clone_box(), Vec::new()))
            })
        });
        Self {
            body_roles,
            body_outputs: Some(body_outputs),
            ..callee
        }
    }

    /// The roles of a body's parameters after its positional ones, in order.
    pub fn body_roles(&self) -> &[InheritedRole] {
        &self.body_roles
    }

    /// Starts compiling it, as a child of `task`, unless it already is: the
    /// future only awaits it, so a build starts every callee it reaches
    /// before awaiting any. Its error is not this future's but the callee's,
    /// cached with it and read by [`Self::compiled`]; this one fails only
    /// when the compile could not run to its end - cancelled, or the task
    /// system gone.
    pub fn start(&self, task: &TaskContext) -> impl Future<Output = Result<()>> + Send + 'static {
        let started = self.compiled.get().is_none().then(|| {
            task.spawn(CompileCallee {
                callee: self.clone(),
            })
        });
        let cell = self.compiled.clone();
        async move {
            if let Some(handle) = started {
                let compiled = handle?.await?;
                // A compile joined by its key may have filled the cell of
                // another callee of the same key.
                cell.get_or_init(|| compiled);
            }
            Ok(())
        }
    }

    /// What it compiled to, once [`Self::start`] has compiled it, or why it
    /// does not compile.
    pub fn compiled(&self) -> Result<&Compiled> {
        self.compiled
            .get()
            .with_internal_context(|| format!("{} is linked before it compiled", self.name))?
            .as_ref()
            .map_err(Error::clone)
    }

    /// What its compile is shared under, if it is shared.
    pub fn key(&self) -> Option<&str> {
        self.key.as_deref()
    }

    /// Whether the two are clones of one callee, sharing one compile.
    pub fn is_same(&self, other: &Callee) -> bool {
        Arc::ptr_eq(&self.compiled, &other.compiled)
    }

    /// Its DataNode built, then compiled like every unit, and what both
    /// degraded.
    async fn build_and_compile(&self, task: &TaskContext) -> Result<(Module, Vec<Error>)> {
        let (node, mut warnings) = (self.build)(task).await?;
        let (module, compile_warnings) = match &self.body_outputs {
            Some(outputs) => compile_body(node, outputs, task).await?,
            None => compile_unit(node, task).await?,
        };
        warnings.extend(compile_warnings);
        Ok((module, warnings))
    }
}

fn debug_whether_compiled(
    compiled: &Arc<OnceLock<Result<Compiled>>>,
    formatter: &mut std::fmt::Formatter<'_>,
) -> std::fmt::Result {
    std::fmt::Debug::fmt(&compiled.get().is_some(), formatter)
}

/// Compiles a callee and fills its cell, so every build after it links the
/// callee at once. With a key, two builds asking for it while it compiles
/// share one compile, which goes on when the build that started it is
/// superseded: the next build reads what it fills. See
/// `230-Scene Compiles as Tasks.md`.
struct CompileCallee {
    callee: Callee,
}

impl std::fmt::Debug for CompileCallee {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CompileCallee")
            .field("name", &self.callee.name)
            .finish()
    }
}

impl Task for CompileCallee {
    /// The compile's own outcome, its error included, as the cell caches it.
    type Output = Result<Compiled>;

    fn name(&self) -> String {
        format!("Compile {}", self.callee.name)
    }

    /// The build that starts it waits for it.
    fn family(&self) -> Family {
        Family::Awaited
    }

    fn lane(&self) -> Lane {
        Lane::Cpu
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    /// Only a keyed compile is wanted by a build other than the one that
    /// started it.
    fn when_unwanted(&self) -> WhenUnwanted {
        match self.callee.key {
            Some(_) => WhenUnwanted::Continue,
            None => WhenUnwanted::Cancel,
        }
    }

    fn visibility(&self) -> Visibility {
        Visibility::Invisible
    }

    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Allowed
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        let key = self.callee.key.clone()?;
        Some((TaskKey(key), KeyPolicy::Dedup))
    }

    async fn run(self, task: TaskContext) -> Result<Result<Compiled>> {
        let compiled = match self.callee.build_and_compile(&task).await {
            Ok((module, warnings)) => Ok(Compiled {
                module: Arc::new(module),
                warnings,
            }),
            // Not the callee's: a later build compiles it again.
            Err(error) if is_cancelled(&error) => return Err(error),
            Err(error) => Err(error.context(format!("{} does not compile", self.callee.name))),
        };
        Ok(self.callee.compiled.get_or_init(|| compiled).clone())
    }
}
