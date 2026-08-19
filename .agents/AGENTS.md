# AI Context & Rules

This repository relies on configurations and rules originally created for Claude. You must seamlessly integrate with this existing setup by reading the original files directly.

## 1. Project Guidelines (Read on Startup)
The authoritative rules and coding guidelines for this repository are stored at the root of the workspace.
Whenever you start a new conversation or task, you **MUST** use your `view_file` tool to read the following files:
1. `AGENTS.md` (Workspace root) - project overview, repo layout, architecture. It references `guidelines/GENERAL.md`, so read that too.
2. `guidelines/GENERAL.md` - coding guidelines (code quality, naming, error handling, testing, gotchas). It points to area deep-dives in `guidelines/ir-architecture.md`, `runtime.md`, `glsl.md`, `comments.md`, `build-ci.md` - read the relevant one before working in that area.

Do not skip this step. These files contain the project architecture, git workflows, and coding rules which act as the single source of truth.

## 2. Dynamic Slash Commands (Read on Trigger)
The user has custom workflows defined in the `.claude/commands/` directory.
If the user's prompt includes a slash command (e.g., `/code-review`, `/dev-doc`, `/end-session-recap`), you **MUST**:
1. Identify the command name (e.g., `code-review`).
2. Use your `view_file` tool to read `.claude/commands/<command-name>.md` from the workspace root.
3. Faithfully follow the instructions within that markdown file to execute the user's requested workflow.
