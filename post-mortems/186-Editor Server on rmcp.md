# Editor Server on rmcp

*2026 September 30*

*Status: implemented.*

`178-Editor HTTP and MCP.md` built the editor's HTTP server on a blocking `tiny_http` thread, with the MCP protocol hand-written as `json!` literals, and a `coollab-mcp` shim that forwarded JSON-RPC blindly with `ureq`. The user asked whether existing crates could have saved that manual work. Two things made the answer yes. First, some commands answer later: `window.screenshot` after the next paint, and exporting (once the Task system exists) minutes later. Second, the user wanted MCP's latest revision, 2026-07-28. That revision removes the `initialize` handshake in favour of per-request `_meta`, removes sessions, requires `Mcp-Method` / `Mcp-Name` headers that the server checks against the body, and adds the Tasks extension (SEP-2663) for long calls. Clients on older revisions still send `initialize`, so a server must speak both. The server is now `rmcp` (the official Rust SDK) behind `axum`, on one thread running a single-threaded tokio runtime. The shim is a typed `rmcp` proxy. A command that answers later returns `CommandCompletion::Pending`.

## Alternatives considered

**An async runtime, vs. the blocking thread.** ~~178's argument stood on its own terms: async pays only at hundreds of idle connections, and would not remove the channel to the egui frame loop.~~ It missed commands whose answer comes later. Holding such a request open on a blocking thread needed a special case in four places: the `CommandOutput::PendingWindowCapture` marker, `mcp::Reply::AfterWindowCapture`, `server::Protocol` and `server::AwaitingWindowCapture`. It also put JSON-RPC formatting on the UI thread, because the late answer had to be written in the protocol the request came in on. Export would have needed a second copy of all of it. The user accepted tokio, expecting the runtime to need it anyway. I voiced one reservation: tokio is built for waiting on I/O, and CPU/GPU-bound export work belongs on its own threads, so the server's tokio must not dictate the Task system's design. Now the UI only runs a `CommandCall` and replies with a completion. Wire formatting happens on the server thread. Waiting has two stages: 30 s for the UI to run the command, which detects a frozen UI, then no limit on a `Pending` answer.

**`rmcp`, vs. `rust-mcp-schema`, vs. our hand-written JSON.** `rust-mcp-schema` (MIT, depends only on `serde` and `serde_json`, generated from the spec) was the pick while tokio was off the table. It would have made field names type-checked and kept the sync design. `rmcp` was rejected at first only because it depends on tokio unconditionally, and tokio was not in our dependency graph. Once async was accepted, the 2026-07-28 upgrade settled it: with types alone we would hand-write version negotiation for both lifecycles, the header checks and Tasks, and `rmcp` already does all of it. The cost is tokio, hyper, axum and, in the shim, reqwest. All are permissively licensed.

**The shim as a typed `rmcp` proxy, vs. a blind forwarder, vs. a URL in the client config, vs. a broker.** Keeping the forwarder looked like about ten lines at first, since `Mcp-Method` and `Mcp-Name` derive from the body and `Mcp-Param-*` only applies to schema properties annotated `x-mcp-header`, which we have none of. That estimate was wrong. It would also have to:
- turn SSE answers back into stdout lines,
- handle concurrent requests (a 2026 client keeps `subscriptions/listen` open),
- translate between the two lifecycles,
- route task ids.

That is hand-coding the protocol. Configuring the editor's URL directly, with Claude Code's `headersHelper` supplying the token, removes a hop but brings back 178's reasons for the shim:
- A fixed port means whichever editor holds it wins, which is the stale-build trap.
- A client started before Coollab has no tools until a manual reconnect.
- `headersHelper` exists only in Claude Code, and some clients accept only stdio servers in their local config.

A broker on a fixed port (the first editor, or the planned launcher) either needs the port handoff that 178 rejected for its races, or needs a daemon that must already be running. The typed proxy serves stdio with `rmcp` and is an `rmcp` client of the chosen editor, so it still knows nothing about the commands.

It also fixes a gap in the old shim: a client that started before Coollab never saw the editor's tools. The shim now reads the session directory every second and sends `tools/list_changed` when editors start or quit. Peers on the `initialize` handshake get it directly; 2026 clients get it through `listen()`. It identifies an editor by process id, not port: an editor restarted on the same port has a new token, and a selection must not pass to whatever process takes the port next.

**A Task decided per call, vs. a per-command "long-running" flag.** A flag would be an enum on every registry entry, like `Mutates`. Instead, a `Pending` answer is waited on for 1 s (an arbitrary number). If it is still missing, the call becomes a Task when the client declared the tasks extension, and is otherwise held open. A screenshot, ready one frame later, stays a plain answer with no polling round trips, and no command needs classifying. `rmcp` tools don't declare task support either. `rmcp` only implements the 2026-07-28 Tasks extension, so a client on an older revision always gets the held-open request.

**Task TTL `None`, vs. a bound.** I first proposed 1 hour. The user pointed out that a video export can take longer and asked whether reporting progress would keep a task alive. It wouldn't: SEP-2663 lets a server fail a task once its TTL passes, counted from creation, and nothing extends it. So the TTL is entirely the server's choice, and we choose none. `rmcp`'s 5-minute default would have failed any long export. The cost is that finished tasks are never evicted while the editor runs. That is small, because only calls slower than a second become tasks.

**Cancelling by dropping the receiver, vs. a cancellation token.** A `PendingOutput` wraps a oneshot receiver. A client that hangs up, cancels, or cancels its task drops it, and the work checks `PendingOutputSender::is_abandoned()` before running. A command issued from the UI, which nobody waits for, is abandoned the same way. ~~A separate token would carry a signal the channel already carries.~~ Still true of *answers*; a *job* (an export) keeps running when its client disconnects, and is cancelled through its task's registry flag instead - the task declares which (`192-Task System.md`).

**`CommandCompletion`, and `execute` returning it.** A pending answer is not an output: it can't be a batch step and it can't be serialized. Keeping it inside `CommandOutput` (as `PendingWindowCapture` was) moved both mistakes to runtime. So `Command::execute` returns the call's state, and `CommandOutput` stays the value. The user found `CommandOutcome` / `CommandOutput` too alike and chose `CommandCompletion`. I noted that `Pending` and `Unavailable` are not completions and proposed `CommandStatus`, which matches the wire's `"status"` tag. The user kept `CommandCompletion`.
