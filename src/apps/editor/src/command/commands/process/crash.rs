use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Crashes the editor on purpose: to try what a crash leaves, the log up to
/// its last line and the prompt to report it at the next launch. Everything
/// not saved is lost.
#[derive(Default, Deserialize, JsonSchema)]
pub struct Crash {
    #[serde(default)]
    pub kind: CrashKind,
}

/// How the editor dies.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CrashKind {
    /// A panic of ours: the panic hook logs it, with a backtrace.
    #[default]
    Panic,
    /// A C library's `abort`, which no panic hook sees: what the fatal
    /// handlers are for (`logging/fatal.rs`).
    Abort,
}

impl Command for Crash {
    fn execute(self: Box<Self>, _ctx: &mut CommandContext) -> Result<CommandCompletion> {
        // The line a crash must not lose: the last one before it.
        tracing::info!(target: "coollab::crash", "crashing on purpose, from the Debug menu");
        match self.kind {
            #[expect(
                clippy::panic,
                reason = "the one deliberate panic: a crash is what this debug command is for"
            )]
            CrashKind::Panic => {
                panic!("a pretend crash, from the Debug menu, to try how crashes are reported")
            }
            #[expect(
                unsafe_code,
                reason = "a hard crash, without the panic hook, is what this debug command is for"
            )]
            // SAFETY: `abort` ends the process; it has no precondition.
            CrashKind::Abort => unsafe { libc::abort() },
        }
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Crash the editor".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// Loses whatever is not saved.
impl StaticRisk for Crash {
    const RISK: Risk = Risk::Destructive;
}
