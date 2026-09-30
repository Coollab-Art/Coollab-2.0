//! MCP over the HTTP server: JSON-RPC 2.0 messages on `POST /mcp`, the
//! Streamable HTTP transport with plain JSON answers. Every command is a
//! tool, generated from the registry, so adding a command adds a tool with
//! no change here. Pure functions over JSON values, so the whole protocol is
//! testable without a socket.

use crate::command::{CommandOutcome, CommandOutput, Mutates, registry};
use serde_json::{Value, json};
use utils::Result;

/// The MCP protocol revision this speaks.
const PROTOCOL_VERSION: &str = "2025-06-18";

/// How [`respond`] answers a message that expects one.
#[derive(Debug)]
pub enum Reply {
    Now(Value),
    /// A `tools/call` whose result is the window as the next frame paints it:
    /// answer it with [`tool_call_answer`] once that frame is captured.
    AfterWindowCapture {
        id: Value,
    },
}

/// Answers one JSON-RPC message. `None` for a notification, which gets no
/// reply; `run` executes a command call on the UI's behalf.
pub fn respond(
    message: &Value,
    run: &mut dyn FnMut(registry::CommandCall) -> Result<CommandOutcome>,
) -> Option<Reply> {
    let id = message.get("id").cloned();
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    // A notification has no id and expects no answer.
    let id = id?;
    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "coollab", "version": env!("CARGO_PKG_VERSION") },
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => match call_tool(&params, run) {
            Ok(Ok(CommandOutcome::Done(CommandOutput::PendingWindowCapture))) => {
                return Some(Reply::AfterWindowCapture { id });
            }
            Ok(outcome) => Ok(tool_result(outcome)),
            Err(error) => Err(error),
        },
        _ => Err((-32601, format!("unknown method `{method}`"))),
    };
    Some(Reply::Now(envelope(id, result)))
}

/// The answer to a `tools/call` that [`respond`] deferred, now that its
/// outcome is known.
pub fn tool_call_answer(id: Value, outcome: Result<CommandOutcome>) -> Value {
    envelope(id, Ok(tool_result(outcome)))
}

fn envelope(id: Value, result: std::result::Result<Value, (i64, String)>) -> Value {
    match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => json!({
            "jsonrpc": "2.0", "id": id,
            "error": { "code": code, "message": message },
        }),
    }
}

/// Every registered command, as an MCP tool. The description is the
/// command's doc comment, via its schema.
fn tools() -> Vec<Value> {
    registry::REGISTRY
        .iter()
        .map(|info| {
            let mut schema = (info.schema)().to_value();
            let description = schema
                .get("description")
                .cloned()
                .unwrap_or(Value::String(String::new()));
            // A command with no arguments has a `null` schema; MCP wants an
            // object schema for every tool.
            if !schema.is_object() || schema.get("type").and_then(Value::as_str) == Some("null") {
                schema = json!({ "type": "object", "properties": {} });
            }
            json!({
                "name": info.id,
                "description": description,
                "inputSchema": schema,
                // Lets a client run a query without asking the user first.
                "annotations": { "readOnlyHint": info.mutates == Mutates::Nothing },
            })
        })
        .collect()
}

/// Runs the call; `Err` only for a malformed request.
fn call_tool(
    params: &Value,
    run: &mut dyn FnMut(registry::CommandCall) -> Result<CommandOutcome>,
) -> std::result::Result<Result<CommandOutcome>, (i64, String)> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or((-32602, "tools/call needs a `name`".to_owned()))?;
    let arguments = params.get("arguments").cloned();
    Ok(run(registry::CommandCall {
        id: name.to_owned(),
        args: arguments,
    }))
}

/// A failure to run is reported *as the tool's result* with `isError`, as MCP
/// asks, so the model sees the message; a protocol error is only for a
/// malformed request.
fn tool_result(outcome: Result<CommandOutcome>) -> Value {
    let error = |text: String| {
        json!({
            "content": [{ "type": "text", "text": text }],
            "isError": true,
        })
    };
    match outcome {
        Ok(CommandOutcome::Done(output)) => match successful_tool_result(output) {
            Ok(result) => result,
            Err(text) => error(text),
        },
        Ok(CommandOutcome::Unavailable { reason }) => {
            error(format!("Cannot run right now: {reason}"))
        }
        Err(failure) => error(failure.to_string()),
    }
}

/// What a command returned, in MCP's content vocabulary: an image goes inline
/// as an image block, everything else as text. A batch's outputs nest, which
/// content blocks cannot, so they come as `structuredContent` - with the same
/// JSON as text too, as MCP asks, for a client that reads only the blocks.
fn successful_tool_result(output: CommandOutput) -> std::result::Result<Value, String> {
    let content = match output {
        CommandOutput::Nothing => vec![json!({ "type": "text", "text": "done" })],
        CommandOutput::Node(id) => vec![json!({
            "type": "text",
            "text": serde_json::to_string(&json!({ "node": id })).unwrap_or_default(),
        })],
        CommandOutput::Json(value) => vec![json!({
            "type": "text",
            "text": serde_json::to_string_pretty(&value).unwrap_or_default(),
        })],
        CommandOutput::Image(png) => {
            use base64::Engine;
            vec![json!({
                "type": "image",
                "data": base64::engine::general_purpose::STANDARD.encode(png),
                "mimeType": "image/png",
            })]
        }
        CommandOutput::Batch(_) => {
            let outputs = serde_json::to_value(&output).map_err(|error| error.to_string())?;
            return Ok(json!({
                "content": [{ "type": "text", "text": outputs.to_string() }],
                "structuredContent": { "outputs": outputs },
            }));
        }
        // `respond` defers these; one reaching here was never waited for.
        CommandOutput::PendingWindowCapture => {
            return Err(
                "internal error: the window capture was never taken - this is a bug".to_owned(),
            );
        }
    };
    Ok(json!({ "content": content }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `run` that never runs anything - these tests are about the protocol.
    fn unused(_: registry::CommandCall) -> Result<CommandOutcome> {
        Err("not expected to run".into())
    }

    /// The answer to a message that is answered on the spot.
    fn answered_now(reply: Option<Reply>) -> Value {
        match reply {
            Some(Reply::Now(answer)) => answer,
            other => panic!("expected an answer now, got {other:?}"),
        }
    }

    #[test]
    fn a_notification_gets_no_answer() {
        let message = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        assert!(respond(&message, &mut unused).is_none());
    }

    #[test]
    fn every_command_is_listed_as_a_tool_with_an_object_schema() {
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
        let answer = answered_now(respond(&message, &mut unused));
        let tools = answer["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), registry::REGISTRY.len());
        for tool in tools {
            assert_eq!(tool["inputSchema"]["type"], "object", "{}", tool["name"]);
            assert!(
                tool["description"]
                    .as_str()
                    .is_some_and(|text| !text.is_empty())
            );
        }
    }

    /// The model must see why a call did not run, as the tool's own result.
    #[test]
    fn an_unavailable_command_is_a_tool_error_not_a_protocol_error() {
        let message = json!({
            "jsonrpc": "2.0", "id": 7, "method": "tools/call",
            "params": { "name": "history.undo" },
        });
        let mut run = |_call: registry::CommandCall| {
            Ok(CommandOutcome::Unavailable {
                reason: "nothing to undo".to_owned(),
            })
        };
        let answer = answered_now(respond(&message, &mut run));
        assert!(answer.get("error").is_none());
        assert_eq!(answer["result"]["isError"], true);
        assert_eq!(answer["id"], 7);
    }

    #[test]
    fn an_image_comes_back_inline() {
        let message = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "preview.screenshot" },
        });
        let mut run = |_call: registry::CommandCall| {
            Ok(CommandOutcome::Done(CommandOutput::Image(vec![1, 2, 3])))
        };
        let answer = answered_now(respond(&message, &mut run));
        assert_eq!(answer["result"]["content"][0]["type"], "image");
        assert_eq!(answer["result"]["content"][0]["mimeType"], "image/png");
    }

    /// A window capture is answered after the next paint, and that late
    /// answer still reaches the call it belongs to.
    #[test]
    fn a_window_capture_is_answered_once_the_frame_is_painted() {
        let message = json!({
            "jsonrpc": "2.0", "id": 9, "method": "tools/call",
            "params": { "name": "window.screenshot" },
        });
        let mut run = |_call: registry::CommandCall| {
            Ok(CommandOutcome::Done(CommandOutput::PendingWindowCapture))
        };
        let Some(Reply::AfterWindowCapture { id }) = respond(&message, &mut run) else {
            panic!("the call was answered before the frame was painted");
        };
        let answer = tool_call_answer(
            id,
            Ok(CommandOutcome::Done(CommandOutput::Image(vec![1, 2, 3]))),
        );
        assert_eq!(answer["id"], 9);
        assert_eq!(answer["result"]["content"][0]["type"], "image");
    }

    /// Nested batches keep their shape, which flat content blocks could not.
    #[test]
    fn a_batch_answers_its_outputs_nested() {
        let message = json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": { "name": "history.batch" },
        });
        let mut run = |_call: registry::CommandCall| {
            Ok(CommandOutcome::Done(CommandOutput::Batch(vec![
                CommandOutput::Nothing,
                CommandOutput::Batch(vec![CommandOutput::Json(json!(1))]),
            ])))
        };
        let answer = answered_now(respond(&message, &mut run));
        assert_eq!(
            answer["result"]["structuredContent"]["outputs"],
            json!([null, [{ "value": 1 }]])
        );
    }

    #[test]
    fn an_unknown_method_is_a_protocol_error() {
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "resources/list" });
        let answer = answered_now(respond(&message, &mut unused));
        assert!(answer.get("error").is_some());
    }
}
