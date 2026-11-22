# Bug Report Project

*2026 November 22*

A bug report sent the project as `document.dump`'s JSON: nodes, wires, pin values, a summary to read, not a project. Reproducing a report meant rebuilding the graph UiNode by UiNode through the editor's MCP, which is slow and loses whatever the dump leaves out. A report now carries a project folder the editor opens, with the user's name taken out of it.

## Alternatives considered

**A project folder, vs. the dump, vs. both.** The folder is what `Save as` writes - the manifest and one snapshot of the document - built in memory by `project::copy_files`; reproducing is opening it. Sending the dump beside it was rejected: the dump is derived from the document, so the folder already holds everything it says, and it would be a second copy of the same data to keep in sync with the dialog's promise. The preview (`feedback.preview`) shows the project as its size, like the performance report.

**The document as it is now (a shallow snapshot), vs. its whole history.** `Snapshot::of_state` exports at the current frontiers without the operations that led there. The full snapshot carries everything the user ever deleted - text, nodes, paths they removed on purpose - and grows with every session; a bug is reproduced from the current state. Opening one and editing it on was checked: the test opens a report's project, adds a UiNode and finds both after a restart.

**A fresh project id, vs. the user's.** The project opens as a project of its own, never mistaken for the user's own - in the recent list, or if the same machine ever opens both.

**One `project.zip` part, vs. the endpoint storing each file at its path, vs. the reader rebuilding the folder.** The editor zips the folder and the endpoint stores it whole, checking only the zip's magic bytes; the reader unzips it with a cap per file and a refusal of any name leaving the folder (`scripts/fetch_report.py`). The endpoint storing `project.coollab` and `.coollab/snapshots/x.loro` at fixed paths would teach the website the editor's folder layout; sending the snapshot alone and writing the manifest in Python would duplicate the manifest's versioned format in a second language. The unsent-report .zip holds the same files under `project/`.

**No support for the dump on the endpoint.** Nothing is released yet - no tag; `2.0.0-alpha.1` is the version in `Cargo.toml` - so only dev builds ever sent a `project` as JSON, and `GENERAL.md`'s "no backward compatibility yet" applies. The first version kept accepting it, with a TODO, before the absence of a release was checked.

**Redacting every string of a fork of the document, vs. the fields known to hold a name.** The project held more than the log: linked files' absolute paths, the files assets were copied from and scenes imported from, all under the home folder, and each session's `Person` - "<OS user name> (<machine name>)" by default - again in each asset's `refreshed_by`. `feedback::redacted` forks the document, walks every container (maps, lists, movable lists, texts, trees) and rewrites each value through its JSON with the log's own `redact_home`, which already knows how JSON escapes a Windows path, then replaces each person's name with "Person 1", "Person 2"; the shallow export leaves no trace of the originals. Redacting the known fields was rejected: a field added later with a path or a name would leak until someone remembered this list. The project still works: the `~` paths name files that were never sent, and a person's name is only shown. What stays is a collaborator's own home folder in the paths they linked, unless their user name is spelled as their person's name - catching any `C:\Users\<name>` would mean guessing at path shapes.
