//! What a compilation unit calls: a unit compiled on its own, once, in a task
//! of its own, and linked by whoever calls it - a scene a `HirCall` places,
//! a gated container's body, a state's seed. A callee only builds
//! the HirNode it is: the compiler compiles it, through `compile_unit` like
//! every unit. See `231-Callees Compiled by the Compiler.md`.
//!
//! A callee lives as long as something holds it: a graph placing it, or an executable linking it
//! (`Executable::keeps_alive`) - which is how a holder keeping its callees by weak reference
//! ([`WeakCallee`]) compiles each once for as long as it is in use.

use crate::compile::{
    BodySignature, compile_body, compile_expanded, compile_unit, verify_signature,
};
use crate::hir_graph::ErasedHirNode;
use crate::ir::{IrGraph, ReturnedFunction};
use derivative::Derivative;
use runtime::operations::Executable;
use slots::{InheritedRole, Role};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted, is_cancelled,
};
use utils::{Error, OptionExt, Result};

/// A unit compiled on its own: how its HirNode is built, and the cells its
/// first [`Self::start_build`] and [`Self::start`] fill with what it builds and compiles to, which
/// every clone shares. The build's and the compile's errors are cached with them, and read by
/// whoever links it.
#[derive(Clone, Debug)]
pub struct Callee(Arc<CalleeData>);

/// A [`Callee`] held without keeping it alive.
#[derive(Clone, Debug)]
pub struct WeakCallee(Weak<CalleeData>);

#[derive(Derivative)]
#[derivative(Debug)]
struct CalleeData {
    /// What it is, for the task compiling it: "the scene 'trail.fs'".
    name: String,
    /// Identifies its compile across callees and builds: two callees of
    /// one key share one compile in flight, which goes on when the build
    /// that started it is superseded. `None` for a compile only its holder
    /// wants.
    key: Option<String>,
    #[derivative(Debug = "ignore")]
    unit: Unit,
    #[derivative(Debug(format_with = "debug_whether_filled"))]
    built: OnceLock<Result<Built>>,
    #[derivative(Debug(format_with = "debug_whether_filled"))]
    compiled: OnceLock<Result<Compiled>>,
    /// What a gated container's body is passed and returns; `None` for any
    /// other callee, whose `HirCall` passes its pins and reads its outputs as
    /// they are.
    body: Option<Body>,
    /// It compiled with the code of the functions crossing into it, and returning functions as
    /// code: by the identity of that code (`HirCall`'s specialization).
    #[derivative(Debug = "ignore")]
    specialized: Mutex<HashMap<u64, WeakCallee>>,
    /// The callee it is a specialization of, kept alive by it, so a specialization found again
    /// is found where it was made.
    #[derivative(Debug = "ignore")]
    #[expect(
        dead_code,
        reason = "held only to keep the callee it specializes alive"
    )]
    specializing: Option<Callee>,
}

/// What a callee compiles.
enum Unit {
    /// The HirNode its build gives.
    Built(Arc<BuildFn>),
    /// A graph already expanded: a specialization its caller made, and what its caller composes
    /// of the functions it returns.
    Specialized {
        graph: Mutex<IrGraph>,
        returned: Vec<ReturnedFunction>,
    },
}

impl Unit {
    fn built(
        build: impl for<'a> Fn(&'a TaskContext) -> BuildFuture<'a> + Send + Sync + 'static,
    ) -> Self {
        Self::Built(Arc::new(build))
    }
}

/// A gated container's body, as its callee holds it.
#[derive(Debug)]
struct Body {
    signature: BodySignature,
    /// The roles of its parameters after the positional ones its container
    /// passes: the container forwards them from its own pins of those roles.
    roles: Vec<InheritedRole>,
}

/// What a callee compiled to.
#[derive(Debug, Clone)]
pub struct Compiled {
    pub executable: Arc<Executable>,
    /// What built or compiled degraded (an ISF pass reading a buffer no pass wrote
    /// yet).
    pub warnings: Vec<Error>,
}

/// What a callee built to: the HirNode it compiles - which a caller composing the functions it
/// returns expands - and what built degraded.
#[derive(Debug)]
pub struct Built {
    pub node: Box<dyn ErasedHirNode>,
    pub warnings: Vec<Error>,
}

impl Clone for Built {
    fn clone(&self) -> Self {
        Self {
            node: self.node.clone_box(),
            warnings: self.warnings.clone(),
        }
    }
}

/// What building a callee returns: the HirNode it compiles, and what built
/// degraded (an ISF pass reading a buffer no pass wrote yet).
pub type BuildFuture<'a> =
    Pin<Box<dyn Future<Output = Result<(Box<dyn ErasedHirNode>, Vec<Error>)>> + Send + 'a>>;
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
        Self::of_unit(name.into(), key, Unit::built(build), None, None)
    }

    /// `node` compiled as a scene of its own, unkeyed: a graph built in code
    /// and placed as a scene.
    pub fn compiling(name: impl Into<String>, node: impl ErasedHirNode + 'static) -> Self {
        let node: Arc<dyn ErasedHirNode> = Arc::new(node);
        Self::new(name, None, move |_| {
            let node = node.clone_box();
            Box::pin(async move { Ok((node, Vec::new())) })
        })
    }

    /// A gated container's body, `node`, held unexpanded: verified to have
    /// `signature` (`verify_signature`), then compiled as a unit of its own
    /// returning what its container reads (`compile_body`).
    pub(crate) fn body(
        name: impl Into<String>,
        node: Box<dyn ErasedHirNode>,
        signature: BodySignature,
    ) -> Self {
        let roles = node
            .input_pins()
            .iter()
            .skip(signature.parameters.len())
            .filter_map(|pin| pin.role().and_then(Role::inherited).cloned())
            .collect();
        let node: Arc<dyn ErasedHirNode> = node.into();
        Self::of_unit(
            name.into(),
            None,
            Unit::built(move |_| {
                let node = node.clone_box();
                Box::pin(async move { Ok((node, Vec::new())) })
            }),
            Some(Body { signature, roles }),
            None,
        )
    }

    /// Its specialization of identity `identity`, the one already made while it is alive, else
    /// the graph `expand` gives, compiled once expanded, named `name`, and the functions it
    /// returns.
    pub(crate) fn specialized(
        &self,
        identity: u64,
        name: impl Into<String>,
        expand: impl FnOnce() -> Result<(IrGraph, Vec<ReturnedFunction>)>,
    ) -> Result<Callee> {
        let mut specialized = utils::lock(&self.0.specialized);
        if let Some(callee) = specialized.get(&identity).and_then(WeakCallee::upgrade) {
            return Ok(callee);
        }
        specialized.retain(|_, callee| callee.0.strong_count() > 0);
        let key = (self.0.key.as_ref()).map(|key| format!("{key}/specialized/{identity:x}"));
        let (graph, returned) = expand()?;
        let callee = Self::of_unit(
            name.into(),
            key,
            Unit::Specialized {
                graph: Mutex::new(graph),
                returned,
            },
            None,
            Some(self.clone()),
        );
        specialized.insert(identity, callee.downgrade());
        Ok(callee)
    }

    fn of_unit(
        name: String,
        key: Option<String>,
        unit: Unit,
        body: Option<Body>,
        specializing: Option<Callee>,
    ) -> Self {
        Self(Arc::new(CalleeData {
            name,
            key,
            unit,
            built: OnceLock::new(),
            compiled: OnceLock::new(),
            body,
            specialized: Mutex::new(HashMap::new()),
            specializing,
        }))
    }

    /// It, held without keeping it alive.
    pub fn downgrade(&self) -> WeakCallee {
        WeakCallee(Arc::downgrade(&self.0))
    }

    /// It, to keep alive as long as an executable linking it lives.
    pub(crate) fn kept_alive(&self) -> Arc<dyn std::any::Any + Send + Sync> {
        self.0.clone()
    }

    pub fn name(&self) -> &str {
        &self.0.name
    }

    /// The functions a specialization returns, which its caller composes.
    pub(crate) fn returned(&self) -> &[ReturnedFunction] {
        match &self.0.unit {
            Unit::Specialized { returned, .. } => returned,
            Unit::Built(_) => &[],
        }
    }

    /// The roles of a body's parameters after its positional ones, in order.
    pub fn body_roles(&self) -> &[InheritedRole] {
        self.0.body.as_ref().map_or(&[], |body| &body.roles)
    }

    /// Starts building it, as a child of `task`, unless it already is or was: the future only
    /// awaits it. Its error is the callee's, cached with it and read by [`Self::built`]; this one
    /// fails only when the build could not run to its end. A callee its caller specialized is
    /// built already.
    pub fn start_build(
        &self,
        task: &TaskContext,
    ) -> impl Future<Output = Result<()>> + Send + 'static {
        let started =
            (self.0.built.get().is_none() && matches!(self.0.unit, Unit::Built(_))).then(|| {
                task.spawn(BuildCallee {
                    callee: self.clone(),
                })
            });
        let callee = self.clone();
        async move {
            if let Some(handle) = started {
                let built = handle?.await?;
                // A build joined by its key may have filled the cell of another callee of it.
                callee.0.built.get_or_init(|| built);
            }
            Ok(())
        }
    }

    /// What it built to, once [`Self::start_build`] has built it, or why it does not build;
    /// `None` before.
    pub fn built(&self) -> Option<Result<&Built>> {
        (self.0.built.get()).map(|built| built.as_ref().map_err(Error::clone))
    }

    /// Starts compiling it, as a child of `task`, unless it already is: the
    /// future only awaits it, so a build starts every callee it reaches
    /// before awaiting any. Its error is not this future's but the callee's,
    /// cached with it and read by [`Self::compiled`]; this one fails only
    /// when the compile could not run to its end - cancelled, or the task
    /// system gone.
    pub fn start(&self, task: &TaskContext) -> impl Future<Output = Result<()>> + Send + 'static {
        let started = self.0.compiled.get().is_none().then(|| {
            task.spawn(CompileCallee {
                callee: self.clone(),
            })
        });
        let callee = self.clone();
        async move {
            if let Some(handle) = started {
                let compiled = handle?.await?;
                // A compile joined by its key may have filled the cell of
                // another callee of the same key.
                callee.0.compiled.get_or_init(|| compiled);
            }
            Ok(())
        }
    }

    /// What it compiled to, once [`Self::start`] has compiled it, or why it
    /// does not compile.
    pub fn compiled(&self) -> Result<&Compiled> {
        self.0
            .compiled
            .get()
            .with_internal_context(|| format!("{} is linked before it compiled", self.0.name))?
            .as_ref()
            .map_err(Error::clone)
    }

    /// What its compile is shared under, if it is shared.
    pub fn key(&self) -> Option<&str> {
        self.0.key.as_deref()
    }

    /// Whether the two are clones of one callee, sharing one compile.
    pub fn is_same(&self, other: &Callee) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Its HirNode built, and what built degraded: what its build cell caches.
    async fn build(&self, task: &TaskContext) -> Result<Built> {
        let Unit::Built(build) = &self.0.unit else {
            return Err(utils::internal_error!(
                "{} is built by the caller specializing it",
                self.0.name
            ));
        };
        let (node, warnings) = build(task).await?;
        Ok(Built { node, warnings })
    }

    /// Its HirNode built - or the build its cell holds - then compiled like every unit, and what
    /// both degraded.
    async fn build_and_compile(&self, task: &TaskContext) -> Result<(Executable, Vec<Error>)> {
        let graph = match &self.0.unit {
            Unit::Specialized { graph, .. } => utils::lock(graph).clone(),
            Unit::Built(_) => {
                let Built { node, mut warnings } = match self.built() {
                    Some(built) => built?.clone(),
                    None => self.build(task).await?,
                };
                let (executable, compile_warnings) = match &self.0.body {
                    Some(body) => {
                        verify_signature(node.as_ref(), &body.signature)?;
                        compile_body(node, &body.signature.outputs, task).await?
                    }
                    None => compile_unit(node, task).await?,
                };
                warnings.extend(compile_warnings);
                return Ok((executable, warnings));
            }
        };
        compile_expanded(graph, task).await
    }
}

impl WeakCallee {
    /// The callee, while something keeps it alive.
    pub fn upgrade(&self) -> Option<Callee> {
        self.0.upgrade().map(Callee)
    }
}

fn debug_whether_filled<T>(
    cell: &OnceLock<T>,
    formatter: &mut std::fmt::Formatter<'_>,
) -> std::fmt::Result {
    std::fmt::Debug::fmt(&cell.get().is_some(), formatter)
}

/// Builds a callee's HirNode, so a caller composing the functions it returns, or specializing it
/// with the code of the functions crossing into it, expands it. Keyed as its compile is.
struct BuildCallee {
    callee: Callee,
}

impl std::fmt::Debug for BuildCallee {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("BuildCallee")
            .field("name", &self.callee.0.name)
            .finish()
    }
}

impl Task for BuildCallee {
    /// The build's own outcome, its error included, as the cell caches it.
    type Output = Result<Built>;

    fn name(&self) -> String {
        format!("Build {}", self.callee.0.name)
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

    fn when_unwanted(&self) -> WhenUnwanted {
        match self.callee.0.key {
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
        let key = self.callee.0.key.clone()?;
        Some((TaskKey(format!("build/{key}")), KeyPolicy::Dedup))
    }

    async fn run(self, task: TaskContext) -> Result<Result<Built>> {
        let built = match self.callee.build(&task).await {
            Ok(built) => Ok(built),
            // Not the callee's: a later build builds it again.
            Err(error) if is_cancelled(&error) => return Err(error),
            Err(error) => Err(error.context(format!("{} does not build", self.callee.0.name))),
        };
        Ok(self.callee.0.built.get_or_init(|| built).clone())
    }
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
            .field("name", &self.callee.0.name)
            .finish()
    }
}

impl Task for CompileCallee {
    /// The compile's own outcome, its error included, as the cell caches it.
    type Output = Result<Compiled>;

    fn name(&self) -> String {
        format!("Compile {}", self.callee.0.name)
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
        match self.callee.0.key {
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
        let key = self.callee.0.key.clone()?;
        Some((TaskKey(key), KeyPolicy::Dedup))
    }

    async fn run(self, task: TaskContext) -> Result<Result<Compiled>> {
        let compiled = match self.callee.build_and_compile(&task).await {
            Ok((executable, warnings)) => Ok(Compiled {
                executable: Arc::new(executable),
                warnings,
            }),
            // Not the callee's: a later build compiles it again.
            Err(error) if is_cancelled(&error) => return Err(error),
            Err(error) => Err(error.context(format!("{} does not compile", self.callee.0.name))),
        };
        Ok(self.callee.0.compiled.get_or_init(|| compiled).clone())
    }
}
