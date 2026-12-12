//! Running the commands a frame collected - the UI's, the test harness's and
//! the HTTP clients' - and recording each: a line in the log (one per
//! gesture for a coalescing command) and an event for `GET /events`.

use crate::command::server::{Server, ServerRequest};
use crate::command::{self, Command, CommandCompletion, CommandContext, Refusal, registry};
use crate::logging::CommandLog;
use utils::Result;
use web_time::Instant;

/// Runs one top-level command and records how it went, for the UI's and a
/// client's alike, so the log and the stream are the whole session.
/// `described` is the command as the log names it when its display name
/// isn't enough (a client's call, with its arguments); `origin` who issued
/// it.
pub(super) fn execute_and_publish(
    command: Box<dyn Command>,
    described: Option<String>,
    origin: &'static str,
    ctx: &mut CommandContext,
    server: Option<&Server>,
    command_log: &mut CommandLog,
) -> Result<CommandCompletion> {
    let name = command.display_name();
    let described = described.unwrap_or_else(|| name.clone());
    let coalesces = command.coalesce().is_some();
    let started = Instant::now();
    let outcome = command::execute(command, ctx);
    let now = ctx.now_in_seconds();
    let status = status_word(&outcome);
    // The task that answers a pending call, to follow in the stream.
    let task = match &outcome {
        Ok(CommandCompletion::Pending(handle)) => Some(handle.id().0),
        _ => None,
    };
    // Only a step that landed joins the gesture's line: one that failed or
    // was refused gets a line of its own, with why.
    let gesture = ctx
        .gesture()
        .filter(|_| coalesces && matches!(outcome, Ok(CommandCompletion::Done(_))));
    match gesture {
        Some(gesture) => command_log.gesture(gesture, &name, origin, now),
        None => {
            let detail = match (&outcome, task) {
                (Ok(CommandCompletion::Unavailable { reason, .. }), _) => format!(": {reason}"),
                (Err(error), _) => format!(": {error}"),
                (_, Some(task)) => format!(" (task #{task})"),
                _ => String::new(),
            };
            let line = format!(
                "{origin}: {described} -> {status}{detail} ({} ms)",
                started.elapsed().as_millis()
            );
            if matches!(outcome, Ok(CommandCompletion::Done(_))) {
                command_log.done(&name, origin, now, line);
            } else {
                command_log.command(line);
            }
        }
    }
    if let Some(server) = server {
        server.publish(&serde_json::json!({
            "command": name,
            "status": status,
            "task": task,
        }));
    }
    outcome
}

/// How a command's run ended, in a word: the `status` of `GET /events` and of
/// the log line, spelled as `POST /command`'s.
fn status_word(outcome: &Result<CommandCompletion>) -> &'static str {
    match outcome {
        Ok(CommandCompletion::Done(_)) => "done",
        Ok(CommandCompletion::Pending(_)) => "pending",
        Ok(CommandCompletion::Unavailable { refusal, .. }) => match refusal {
            Refusal::Blocked => "unavailable",
            Refusal::NothingToDo => "nothing_to_do",
        },
        Err(_) => "error",
    }
}

/// Runs what clients asked over HTTP since last frame and answers each. A
/// pending answer is awaited on the server's side, not here.
pub(super) fn answer_server_requests(
    server: &Server,
    ctx: &mut CommandContext,
    command_log: &mut CommandLog,
) {
    for ServerRequest { call, reply } in server.take_requests() {
        let described = describe_call(&call);
        let answer = match registry::parse(call) {
            Ok(command) => execute_and_publish(
                command,
                Some(described),
                "client",
                ctx,
                Some(server),
                command_log,
            ),
            // Never ran, but the log is the whole session: an agent's
            // malformed call is part of what happened.
            Err(error) => {
                command_log.command(format!("client: {described} -> refused: {error}"));
                Err(error)
            }
        };
        reply.send(answer);
    }
}

/// `graph.add_node {"placing": ...}`, the arguments cut short: a batch
/// can carry a whole document.
fn describe_call(call: &registry::CommandCall) -> String {
    const ARGUMENTS_SHOWN: usize = 500;
    match &call.args {
        None => call.id.clone(),
        Some(args) => {
            let mut text = args.to_string();
            if text.len() > ARGUMENTS_SHOWN {
                let cut = (0..=ARGUMENTS_SHOWN)
                    .rev()
                    .find(|index| text.is_char_boundary(*index))
                    .unwrap_or(0);
                text.truncate(cut);
                text.push_str("...");
            }
            format!("{} {text}", call.id)
        }
    }
}
