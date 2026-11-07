//! `coollab-mcp`: the stdio MCP server an MCP client spawns, which proxies
//! every tool to a running Coollab editor's `/mcp`. It knows nothing about
//! the commands - it lists and calls whatever tools the editor has - so
//! adding a command needs no change here. What it adds is the choice of
//! *which* editor, from the session directory the editor writes, a clear
//! answer when there is none instead of a connection refused, and telling the
//! client when the editor's tools appear or go.
//!
//! Selection is explicit, never a guess: one running editor is used, several
//! are listed and refused until one is named with the `instances.select`
//! tool, none gives a message saying to start Coollab. A stale debug build
//! left running is exactly what a guess would silently pick.
//!
//! Both sides are `rmcp`, which speaks every protocol revision, with or
//! without the `initialize` handshake. Logging goes to stderr, which the
//! client shows and never parses. Why a shim and not a URL:
//! `178-Editor HTTP and MCP.md`; why typed: `186-Editor Server on rmcp.md`.

mod instances;
mod shim;

use rmcp::ServiceExt;
use rmcp::service::{Peer, RoleServer};
use shim::Shim;
use std::process::ExitCode;
use std::time::Duration;

/// How often the session directory is read, to notice an editor starting or
/// quitting.
const WATCH_INTERVAL: Duration = Duration::from_secs(1);

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let shim = Shim::new();
    let service = match shim.clone().serve(rmcp::transport::stdio()).await {
        Ok(service) => service,
        Err(error) => {
            report(&format!("the MCP client did not connect: {error}"));
            return ExitCode::FAILURE;
        }
    };
    tokio::spawn(watch_editors(shim.clone(), service.peer().clone()));
    match service.waiting().await {
        Ok(_) => ExitCode::SUCCESS,
        Err(error) => {
            report(&format!("the MCP session ended with an error: {error}"));
            ExitCode::FAILURE
        }
    }
}

#[expect(
    clippy::print_stderr,
    reason = "stdout carries the MCP protocol, so stderr is the only place a failure can go"
)]
fn report(message: &str) {
    eprintln!("coollab-mcp: {message}");
}

/// Tells the client whenever the set of running editors changes, since that
/// changes which tools it can call. A client on the `initialize` handshake
/// is notified directly, a 2026-07-28 one through `listen`.
async fn watch_editors(shim: Shim, peer: Peer<RoleServer>) {
    let mut editors = instances::running_process_ids();
    loop {
        tokio::time::sleep(WATCH_INTERVAL).await;
        let now = instances::running_process_ids();
        if now != editors {
            editors = now;
            shim.notify_tools_changed();
            // Refused by a 2026-07-28 client, which heard through `listen`.
            let _ = peer.notify_tool_list_changed().await;
        }
    }
}
