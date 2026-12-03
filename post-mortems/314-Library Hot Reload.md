# Library Hot Reload

*2026 December 3*

Step 3b3 of the functions plan. Step 3b had built updates around following: a `follows_origin` flag per project entry, "Always auto update all N nodes" and "Always auto update only this one", following part of a copy's identity (`312-Project Copy Dependencies.md`) - machinery for cases that turned out to be few. A project's own files change only when their author acts; the libraries change under a project while it is open (us editing the shipped library, a user livecoding theirs) or while it is closed (a newer Coollab, a file edited meanwhile). Decided with the user after 3b (2026-12-01..02).

## Alternatives considered

**A library change made while the project is open applies at once, always, vs following chosen per entry.** Following asked the user to opt in, per entry or per UiNode, to something only a save made while the project is open triggers - nobody needs protecting from their own save, and a livecoder had to find the toggle first. Hot reload has no setting: a library change applies to the copies that were at the entry's version just before it (`Document::hot_reloads`), off the undo history (the undo of a livecoded change is editing the file again, the user's words), and a failure is reported once per version. `follows_origin`, its command, the Follow checkboxes and every "Always auto update" item are gone, and with them following as part of a copy's identity.

**A difference found when a project opens is offered, never applied.** A project opened after a Coollab update or after its library's files were edited elsewhere must not move by itself (`208-Project Assets.md`'s "nothing changes by itself"): the change was not made under the user's eyes. The library's first scan, asynchronous and possibly finishing after the project opened, counts as found on opening (`LibraryBatch::Load`), so only later batches (`LibraryBatch::Change`) hot reload.

**A copy kept on an older version of a dependency is not hot reloaded, vs every copy at the entry's previous version.** Found while building it: an Outline split by "Update only this one" onto an older Disk is at its own entry's current version, so a rule reading only the copy's origin would hot reload it when Outline is edited, re-resolving its dependencies and replacing the Disk the user chose to keep. A copy is hot reloaded only when it ran nothing outdated just before the change - its origin and every copy it depends on, transitively, at their entries' versions then; otherwise it is left to the update offered on it.

**A project's own files take each new version of their own text at once, vs offered like a library's.** Their author editing one is the user acting, as when painting in Krita (`208-Project Assets.md`), whether or not the project was open meanwhile (`update_own_files`, `Document::is_own_source_changed`). A difference coming only from a library module such a file imports follows the libraries' rule: offered, the file's own text unchanged.
