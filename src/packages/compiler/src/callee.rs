//! What a compilation unit calls: a unit compiled on its own, once, in a task
//! of its own, and linked by whoever calls it - a scene a `DtnCall` places,
//! a gated container's body, a state's initial value. See
//! `231-Callees Compiled by the Compiler.md`.

use crate::compile::{expand, verify_signature};
use crate::data_graph::ErasedDataNode;
use crate::ir::codegen;
use crate::pin::{InputPin, TypedAtConstruction};
use derivative::Derivative;
use runtime::operations::Module;
use runtime::operations::prelude::DataType;
use slots::Role;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted, is_cancelled,
};
use utils::{Error, OptionExt, Result};

/// A unit compiled on its own: its compile, and the cell its first
/// [`Self::start`] fills, which every clone shares. The compile's error is
/// cached with it like its module, and read by whoever links it.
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
    compile: Arc<CompileFn>,
    #[derivative(Debug(format_with = "debug_whether_compiled"))]
    compiled: Arc<OnceLock<Result<Compiled>>>,
    /// A body's parameters playing an inherited role, after the positional
    /// ones its container passes: the container forwards them from its own
    /// pins of those roles. Empty for any other callee, whose roles are pins
    /// of the node calling it.
    role_parameters: Vec<Role>,
}

/// Whether a container forwards its bodies' role parameters, from its own
/// pins of those roles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ForwardsRoles {
    Yes,
    No,
}

/// What a callee compiled to.
#[derive(Debug, Clone)]
pub struct Compiled {
    pub module: Arc<Module>,
    /// What compiled degraded (an ISF pass reading a buffer no pass wrote
    /// yet).
    pub warnings: Vec<Error>,
}

/// What a callee's compile returns: its module, and what compiled degraded.
pub type CompileFuture<'a> =
    Pin<Box<dyn Future<Output = Result<(Module, Vec<Error>)>> + Send + 'a>>;
type CompileFn = dyn for<'a> Fn(&'a TaskContext) -> CompileFuture<'a> + Send + Sync;

impl Callee {
    /// `compile`, run in a task the first time a build reaching it starts
    /// it. `name` says what it is; `key`, when the compile depends only on
    /// it, shares the compile with every callee of the same key.
    pub fn new(
        name: impl Into<String>,
        key: Option<String>,
        compile: impl for<'a> Fn(&'a TaskContext) -> CompileFuture<'a> + Send + Sync + 'static,
    ) -> Self {
        Self {
            name: name.into(),
            key,
            compile: Arc::new(compile),
            compiled: Arc::new(OnceLock::new()),
            role_parameters: Vec::new(),
        }
    }

    /// A gated container's body, `node`, held unexpanded: verified to take
    /// `parameters` (then, when its container `forwards_roles`, parameters
    /// playing inherited roles) and return `outputs`, then expanded and
    /// compiled as a unit of its own.
    pub(crate) fn body(
        name: impl Into<String>,
        node: Box<dyn ErasedDataNode>,
        parameters: Vec<DataType>,
        outputs: Vec<DataType>,
        forwards_roles: ForwardsRoles,
    ) -> Self {
        let role_parameters = node
            .input_pins()
            .iter()
            .skip(parameters.len())
            .filter_map(|pin| pin.role().cloned())
            .collect();
        let node: Arc<dyn ErasedDataNode> = node.into();
        let callee = Self::new(name, None, move |task| {
            let node = node.clone();
            let (parameters, outputs) = (parameters.clone(), outputs.clone());
            Box::pin(async move {
                verify_signature(node.as_ref(), &parameters, &outputs, forwards_roles)?;
                codegen(expand(node.clone_box())?, task).await
            })
        });
        Self {
            role_parameters,
            ..callee
        }
    }

    /// The roles of a body's parameters after its positional ones, in order.
    pub fn role_parameters(&self) -> &[Role] {
        &self.role_parameters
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

    /// Whether the two are clones of one callee, sharing one compile.
    pub fn is_same(&self, other: &Callee) -> bool {
        Arc::ptr_eq(&self.compiled, &other.compiled)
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
        let compiled = match (self.callee.compile)(&task).await {
            Ok((module, warnings)) => Ok(Compiled {
                module: Arc::new(module),
                warnings,
            }),
            // Not the callee's: a later build compiles it again.
            Err(error) if is_cancelled(&error) => return Err(error),
            Err(error) => Err(error),
        };
        Ok(self.callee.compiled.get_or_init(|| compiled).clone())
    }
}

/// One pin per inherited role `callees`' bodies read, playing it: a
/// container's own pins, which its graph forwards (`DataGraph::add_node`).
pub(crate) fn role_inputs_of<'a>(
    callees: impl IntoIterator<Item = &'a Callee>,
) -> Vec<InputPin<TypedAtConstruction>> {
    let mut roles: Vec<&Role> = Vec::new();
    for role in callees.into_iter().flat_map(Callee::role_parameters) {
        if !roles.contains(&role) {
            roles.push(role);
        }
    }
    roles.into_iter().filter_map(role_input).collect()
}

/// A pin playing the inherited `role`, named and typed after it; `None` for
/// a local role, which a body never forwards (`verify_signature`).
pub fn role_input(role: &Role) -> Option<InputPin<TypedAtConstruction>> {
    let data_type = DataType::Slot(role.inherited_type()?);
    Some(InputPin::new_typed(role.inherited_slot_id()?, data_type).with_role(role.clone()))
}
