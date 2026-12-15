//! What a compilation unit calls: a unit compiled on its own, once, in a task
//! of its own, and linked by whoever calls it - a scene a `HirCall` places,
//! a gated container's body, a state's seed. A callee only builds
//! the HirNode it is: the compiler compiles it, through `compile_unit` like
//! every unit. See `231-Callees Compiled by the Compiler.md`.
//!
//! A callee lives as long as something holds it: a graph placing it, or an executable linking it
//! (`Executable::keep_alive`) - which is how a holder keeping its callees by weak reference
//! ([`WeakCallees`]) compiles each once for as long as it is in use.

use crate::compile::{
    BodySignature, compile_body, compile_expanded, compile_unit, verify_signature,
};
use crate::hir_graph::ErasedHirNode;
use crate::ir::{IrGraph, ReturnedFunction};
use crate::pin::PinType;
use crate::{BakeDecisions, CompileDebugOptions};
use derivative::Derivative;
use runtime::operations::Executable;
use slots::{InheritedRole, Role};
use std::any::Any;
use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::hash::Hash;
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted, is_cancelled,
};
use utils::{Error, OptionExt, Result, internal_error};

/// A unit compiled on its own: how its HirNode is built, and the cells its
/// first [`Self::start_build`] and [`Self::start_compile`] fill with what it builds and compiles
/// to, which every clone shares. The build's and the compile's errors are cached with them, and
/// read by whoever links it.
#[derive(Clone, Debug)]
pub struct Callee(Arc<CalleeData>);

/// A [`Callee`] held without keeping it alive.
#[derive(Clone, Debug)]
struct WeakCallee(Weak<CalleeData>);

/// Callees by what they are made for, each held without keeping it alive: made on the first ask
/// for its key, and found again while something holds it (a graph placing it, an executable
/// linking it) and the compiler's debug options are those it compiles under ([`Callee::new`]).
#[derive(Derivative)]
#[derivative(Debug(bound = ""), Default(bound = ""))]
pub struct WeakCallees<K> {
    #[derivative(Debug = "ignore")]
    callees: Mutex<HashMap<(K, CompileDebugOptions), WeakCallee>>,
}

impl<K: Eq + Hash> WeakCallees<K> {
    /// The callee of `key` while something holds it, else the one `make` makes. `make` runs
    /// unlocked, so it may be slow (a caller expanding a specialization); a callee another thread
    /// made for `key` meanwhile is the one kept.
    pub fn get_or_make<E>(
        &self,
        key: K,
        make: impl FnOnce() -> std::result::Result<Callee, E>,
    ) -> std::result::Result<Callee, E> {
        self.get_or_make_under(CompileDebugOptions::current(), key, make)
    }

    /// [`Self::get_or_make`] under `options`, which `make` makes it under: a callee made under
    /// others meanwhile is returned, not kept.
    fn get_or_make_under<E>(
        &self,
        options: CompileDebugOptions,
        key: K,
        make: impl FnOnce() -> std::result::Result<Callee, E>,
    ) -> std::result::Result<Callee, E> {
        let key = (key, options);
        if let Some(callee) = utils::lock(&self.callees)
            .get(&key)
            .and_then(WeakCallee::upgrade)
        {
            return Ok(callee);
        }
        let made = make()?;
        if made.0.options != options {
            return Ok(made);
        }
        let mut callees = utils::lock(&self.callees);
        if let Some(callee) = callees.get(&key).and_then(WeakCallee::upgrade) {
            return Ok(callee);
        }
        callees.retain(|_, callee| callee.0.strong_count() > 0);
        callees.insert(key, made.downgrade());
        Ok(made)
    }
}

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
    /// The debug options it compiles under, which two callees sharing a compile share.
    options: CompileDebugOptions,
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
    specializations: WeakCallees<u64>,
    /// The callee it is a specialization of, kept alive by it, so a specialization found again
    /// is found where it was made; and whose build's warnings its compile reports.
    #[derivative(Debug = "ignore")]
    specialized_from: Option<Callee>,
}

/// What a callee compiles.
enum Unit {
    /// The HirNode its build gives.
    ToBuild(Arc<BuildFn>),
    /// A graph already expanded: a specialization its caller made, and what its caller composes
    /// of the functions it returns.
    Specialized {
        /// Taken by its compile, which puts it back only when cancelled: a later build compiles
        /// it again.
        graph: Mutex<Option<IrGraph>>,
        returned: Vec<ReturnedFunction>,
    },
}

impl Unit {
    fn to_build(
        build: impl for<'a> Fn(&'a TaskContext) -> BuildFuture<'a> + Send + Sync + 'static,
    ) -> Self {
        Self::ToBuild(Arc::new(build))
    }
}

/// A gated container's body, as its callee holds it.
#[derive(Debug)]
struct Body {
    signature: BodySignature,
    /// The roles of its parameters after the positional ones its container
    /// passes, as declared before it compiles: the container forwards them from its own pins of
    /// those roles, and the roles its compile adds from pins it adds then
    /// (`pass_roles_callees_read`).
    roles: Vec<InheritedRole>,
}

/// What a unit - a callee, a root - compiled to.
#[derive(Debug, Clone)]
pub struct Compiled {
    pub executable: Arc<Executable>,
    /// What built or compiled degraded (an ISF pass reading a buffer no pass wrote
    /// yet).
    pub warnings: Vec<Error>,
    /// What each composition decided to read baked, and why: its own and its callees'.
    pub bake_decisions: BakeDecisions,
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
    /// with every callee of the same key. It compiles under the debug options as they are now.
    pub fn new(
        name: impl Into<String>,
        key: Option<String>,
        build: impl for<'a> Fn(&'a TaskContext) -> BuildFuture<'a> + Send + Sync + 'static,
    ) -> Self {
        let options = CompileDebugOptions::current();
        Self::of_unit(name.into(), key, options, Unit::to_build(build), None, None)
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
            CompileDebugOptions::current(),
            Unit::to_build(move |_| {
                let node = node.clone_box();
                Box::pin(async move { Ok((node, Vec::new())) })
            }),
            Some(Body { signature, roles }),
            None,
        )
    }

    /// Its specialization for the code of identity `identity` crossing into it: the one already
    /// made while something holds it, else one compiling the graph `expand` gives - the
    /// specialization expanded under `options`, its caller's - named `name`, returning the
    /// functions `expand` gives too.
    pub(crate) fn specialized(
        &self,
        identity: u64,
        options: CompileDebugOptions,
        name: impl Into<String>,
        expand: impl FnOnce() -> Result<(IrGraph, Vec<ReturnedFunction>)>,
    ) -> Result<Callee> {
        self.0
            .specializations
            .get_or_make_under(options, identity, || {
                let key =
                    (self.0.key.as_ref()).map(|key| format!("{key}/specialized/{identity:x}"));
                let (graph, returned) = expand()?;
                Ok(Self::of_unit(
                    name.into(),
                    key,
                    options,
                    Unit::Specialized {
                        graph: Mutex::new(Some(graph)),
                        returned,
                    },
                    None,
                    Some(self.clone()),
                ))
            })
    }

    fn of_unit(
        name: String,
        key: Option<String>,
        options: CompileDebugOptions,
        unit: Unit,
        body: Option<Body>,
        specialized_from: Option<Callee>,
    ) -> Self {
        Self(Arc::new(CalleeData {
            name,
            key,
            options,
            unit,
            built: OnceLock::new(),
            compiled: OnceLock::new(),
            body,
            specializations: WeakCallees::default(),
            specialized_from,
        }))
    }

    /// It, held without keeping it alive.
    fn downgrade(&self) -> WeakCallee {
        WeakCallee(Arc::downgrade(&self.0))
    }

    /// What keeps it alive as long as an executable linking it lives.
    pub(crate) fn keep_alive_handle(&self) -> Arc<dyn Any + Send + Sync> {
        self.0.clone()
    }

    pub fn name(&self) -> &str {
        &self.0.name
    }

    /// The functions a specialization returns, which its caller composes.
    pub(crate) fn returned(&self) -> &[ReturnedFunction] {
        match &self.0.unit {
            Unit::Specialized { returned, .. } => returned,
            Unit::ToBuild(_) => &[],
        }
    }

    /// The roles of a body's parameters after its positional ones, in order, as it declares them
    /// before it compiles: its compile may add more, or widen an audio window
    /// (`pass_roles_callees_read`).
    pub fn body_roles(&self) -> &[InheritedRole] {
        self.0.body.as_ref().map_or(&[], |body| &body.roles)
    }

    /// The types of a body's positional parameters.
    pub(crate) fn body_parameters(&self) -> &[PinType] {
        (self.0.body.as_ref()).map_or(&[], |body| &body.signature.parameters)
    }

    /// Starts building it, as a child of `task`, unless it already is or was: the future only
    /// awaits it. Its error is the callee's, cached with it and read by [`Self::built`]; this one
    /// fails only when the build could not run to its end. A specialization has nothing to build:
    /// its caller hands it its graph expanded.
    pub fn start_build(
        &self,
        task: &TaskContext,
    ) -> impl Future<Output = Result<()>> + Send + 'static {
        let to_build = matches!(self.0.unit, Unit::ToBuild(_));
        self.start::<Build>(to_build, task)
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
    pub fn start_compile(
        &self,
        task: &TaskContext,
    ) -> impl Future<Output = Result<()>> + Send + 'static {
        self.start::<Compile>(true, task)
    }

    /// Starts `S` on it, as a child of `task`, when `wanted` and its cell is empty; the future
    /// awaits it and fills its cell - which a task joined by its key may have filled for another
    /// callee of that key.
    fn start<S: Stage>(
        &self,
        wanted: bool,
        task: &TaskContext,
    ) -> impl Future<Output = Result<()>> + Send + 'static {
        let started = (wanted && S::cell(&self.0).get().is_none()).then(|| {
            task.spawn(StageTask::<S> {
                callee: self.clone(),
                stage: PhantomData,
            })
        });
        let callee = self.clone();
        async move {
            if let Some(handle) = started {
                let done = handle?.await?;
                S::cell(&callee.0).get_or_init(|| done);
            }
            Ok(())
        }
    }

    /// What it compiled to, once [`Self::start_compile`] has compiled it, or why it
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
        let Unit::ToBuild(build) = &self.0.unit else {
            return Err(internal_error!(
                "{} is built by the caller specializing it",
                self.0.name
            ));
        };
        let (node, warnings) = build(task).await?;
        Ok(Built { node, warnings })
    }

    /// Its HirNode built - or the build its cell holds - then compiled like every unit, and what
    /// both degraded.
    async fn build_and_compile(&self, task: &TaskContext) -> Result<Compiled> {
        match &self.0.unit {
            Unit::Specialized { graph, .. } => {
                let taken = utils::lock(graph).take();
                let expanded = taken.with_internal_context(|| {
                    format!("{} is compiled twice at once", self.0.name)
                })?;
                let compiled = compile_expanded(expanded.clone(), task).await;
                if compiled.as_ref().is_err_and(is_cancelled) {
                    *utils::lock(graph) = Some(expanded);
                }
                let compiled = compiled?;
                // What building the callee it specializes degraded, which it compiles.
                let built_warnings =
                    match (self.0.specialized_from.as_ref()).and_then(Callee::built) {
                        Some(built) => built?.warnings.clone(),
                        None => Vec::new(),
                    };
                Ok(Compiled {
                    warnings: [built_warnings, compiled.warnings].concat(),
                    ..compiled
                })
            }
            Unit::ToBuild(_) => {
                let Built { node, warnings } = match self.built() {
                    Some(built) => built?.clone(),
                    None => self.build(task).await?,
                };
                let compiled = match &self.0.body {
                    Some(body) => {
                        verify_signature(node.as_ref(), &body.signature)?;
                        compile_body(node, &body.signature.outputs, self.0.options, task).await?
                    }
                    None => compile_unit(node, self.0.options, task).await?,
                };
                Ok(Compiled {
                    warnings: [warnings, compiled.warnings].concat(),
                    ..compiled
                })
            }
        }
    }
}

impl WeakCallee {
    /// The callee, while something keeps it alive.
    fn upgrade(&self) -> Option<Callee> {
        self.0.upgrade().map(Callee)
    }
}

fn debug_whether_filled<T>(cell: &OnceLock<T>, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    fmt::Debug::fmt(&cell.get().is_some(), formatter)
}

/// What a [`StageTask`] does to a callee: build it, or compile it.
trait Stage: Send + 'static {
    /// What its cell caches, its error included.
    type Done: Clone + Send + Sync + 'static;
    /// What the task's name says it does: "Build", "Compile".
    const VERB: &'static str;
    /// What its key is prefixed with, so a build and a compile of one key never join.
    const KEY_PREFIX: &'static str;
    /// What its error says the callee does not do: "build", "compile".
    const FAILED: &'static str;
    fn cell(callee: &CalleeData) -> &OnceLock<Result<Self::Done>>;
    fn run(callee: Callee, task: TaskContext) -> StageFuture<Self::Done>;
}

type StageFuture<T> = Pin<Box<dyn Future<Output = Result<T>> + Send>>;

/// Builds a callee's HirNode, so a caller composing the functions it returns, or specializing it
/// with the code of the functions crossing into it, expands it.
struct Build;

impl Stage for Build {
    type Done = Built;
    const VERB: &'static str = "Build";
    const KEY_PREFIX: &'static str = "build/";
    const FAILED: &'static str = "build";
    fn cell(callee: &CalleeData) -> &OnceLock<Result<Built>> {
        &callee.built
    }
    fn run(callee: Callee, task: TaskContext) -> StageFuture<Built> {
        Box::pin(async move { callee.build(&task).await })
    }
}

/// Compiles a callee, so every build after it links the callee at once. See
/// `230-Scene Compiles as Tasks.md`.
struct Compile;

impl Stage for Compile {
    type Done = Compiled;
    const VERB: &'static str = "Compile";
    const KEY_PREFIX: &'static str = "";
    const FAILED: &'static str = "compile";
    fn cell(callee: &CalleeData) -> &OnceLock<Result<Compiled>> {
        &callee.compiled
    }
    fn run(callee: Callee, task: TaskContext) -> StageFuture<Compiled> {
        Box::pin(async move { callee.build_and_compile(&task).await })
    }
}

/// Runs a [`Stage`] on a callee and fills its cell. With a key, two builds asking for it while it
/// runs share one run, which goes on when the build that started it is superseded: the next
/// build reads what it fills.
struct StageTask<S> {
    callee: Callee,
    stage: PhantomData<S>,
}

impl<S: Stage> fmt::Debug for StageTask<S> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct(S::VERB)
            .field("name", &self.callee.0.name)
            .finish()
    }
}

impl<S: Stage> Task for StageTask<S> {
    /// Its own outcome, its error included, as the cell caches it.
    type Output = Result<S::Done>;

    fn name(&self) -> String {
        format!("{} {}", S::VERB, self.callee.0.name)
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

    /// Only a keyed one is wanted by a build other than the one that started it.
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
        let CalleeData { key, options, .. } = &*self.callee.0;
        let key = format!("{}{}/{options:?}", S::KEY_PREFIX, key.as_ref()?);
        Some((TaskKey(key), KeyPolicy::Dedup))
    }

    async fn run(self, task: TaskContext) -> Result<Result<S::Done>> {
        let done = match S::run(self.callee.clone(), task).await {
            Ok(done) => Ok(done),
            // Not the callee's: a later build runs it again.
            Err(error) if is_cancelled(&error) => return Err(error),
            Err(error) => {
                Err(error.context(format!("{} does not {}", self.callee.0.name, S::FAILED)))
            }
        };
        Ok(S::cell(&self.callee.0).get_or_init(|| done).clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BakeSetting;
    use std::convert::Infallible;

    fn under(forced_bakes: Option<BakeSetting>) -> CompileDebugOptions {
        CompileDebugOptions { forced_bakes }
    }

    fn new_callee(options: CompileDebugOptions) -> std::result::Result<Callee, Infallible> {
        let build = Unit::to_build(|_| Box::pin(async { Err(internal_error!("never built")) }));
        let key = Some("a scene".to_owned());
        Ok(Callee::of_unit(
            "a scene".to_owned(),
            key,
            options,
            build,
            None,
            None,
        ))
    }

    /// A placed scene's compile reads `bakes.force`: switching it makes the scene a new callee,
    /// which compiles again, and switching it back finds the first while it is held.
    #[test]
    fn a_callee_is_found_again_only_under_the_debug_options_it_was_made_under() {
        let callees = WeakCallees::<u32>::default();
        let get = |options| {
            let Ok(callee) = callees.get_or_make_under(options, 0, || new_callee(options));
            callee
        };
        let as_set = get(under(None));
        let never = get(under(Some(BakeSetting::Never)));
        assert!(!as_set.is_same(&never));
        assert!(as_set.is_same(&get(under(None))));
        assert!(never.is_same(&get(under(Some(BakeSetting::Never)))));
    }
}
