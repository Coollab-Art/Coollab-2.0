# Settings Files and App Folders

*2026 October 26*

*Status: implemented - the `persistence` package, `settings/`, `directories.rs`, and the debug options moved onto them.*

Phase 1 of the serialization plan (`207-Project Document and Sync.md`): how the editor's own small files - the user's settings, the machine's, the debug options - are written so that later versions read them, and which folder each lives in.

## Alternatives considered

**Only what has a user now, vs. the whole core at once.** The plan put the record framing of the project's sync segments in this phase. Nothing here appends records, so it waits for phase 2 and its consumer; so does a storage trait for the browser, which has one implementation today: plain functions, whose browser half answers "not supported", like `files.rs`.

**`{ version, data }`, vs. a field naming what the file holds.** `format`, then `data_kind`, named the kind of data in every file. The user asked why a file whose name we choose should repeat it: `user_settings.json5` already says what it holds. Kept out; the clipboard, which has no name, will get its marker with it (phase 4). `version` alone, since no other version sits beside it any more.

**Settings refuse unknown keys, vs. ignoring them.** serde ignores unknown keys by default, and every setting has a default, so a field renamed without its migration would load as its default and be overwritten at the next save - the user's value lost without a word. `#[serde(deny_unknown_fields)]` turns that into an error the v1 fixtures in `fixtures/` catch, and also flags a typo in a file edited by hand or a file copied to the wrong name. It costs nothing: a file from a newer version is refused by its `version` anyway.

**The debug options stay tolerant, vs. strict like settings.** The user asked for strictness there too, to catch bugs. An unknown debug option id is already reported - a notice naming it - and dropped, so strictness would add no information, only refuse the whole file at every removal of an option, a routine thing for a debug tool (`185-Debug Options.md`). An alias list for options renamed while keeping their meaning was offered and not wanted.

**Folders named by whom the data belongs to, vs. the OS's names.** `Directories { user, machine }` replaces `user_data_directory`, whose comment ("every setting the editor persists") stopped being true. `user` follows the person (roaming `%APPDATA%` on Windows: the user name), `machine` stays on the computer (`%LOCALAPPDATA%`, and on Linux `~/.local/state`, the XDG place for state: the machine id and name, the logs). Splitting matters because a roaming folder can carry a machine id to every machine of a person, making them one. A debug build mirrors both under `user-data/`. The session files keep their own location, computed by `editor-session`: the MCP shim, another binary, finds editors there, and a debug editor must stay findable by an installed shim. The cache folder waits for its first user, and the global library (phase 3) goes in `Documents/Coollab/Library`, visible and easy to put in Google Drive, rather than a hidden roaming folder.

**One save task, vs. one per file.** ~~`SaveSettingsFile`~~ `SaveEditorFile { what, path, contents }` saves the user's settings, the machine's and the debug options; one `Trigger` each keeps the per-file timing. The policies (Background, Blocking lane, `OnQuit::Finish`, cancellation refused) are the same for all three, and saving one of these files is one kind of work whose file is an argument (`guidelines/tasks.md`). The project document gets its own task: appending segments is other work.

**Separate commands per file, vs. one `settings.set`.** `user_settings.set` / `machine_settings.set`: a command's group is the thing it acts on, each validates against its own struct, and the name says whether the change follows the person.

**Retrying while a file is locked inside `utils`, vs. a wrapper in `persistence`.** A sync client holds a file while uploading it, and Windows refuses to replace it. The retry has to see the I/O error's kind, which `utils::write_atomically`'s `Error` no longer carries, so it lives in `utils` (`write_atomically`, the new `read_file`), for every caller.

**The machine's id in a file of its own, vs. inside the machine's settings.** First a field of `MachineSettings`, it forced a list of fields that are not settings, defaults written by hand next to the struct, and a different path for the two settings files. Nobody chooses an id, so it is `machine_id.json5`, and both settings files are the same kind of thing (`SettingsFile`), read, saved, set and listed by one generic path.

**Unset settings written as `null`, vs. a file of only what differs from the defaults.** The first version diffed the serialized settings against the serialized `Default`. Every setting is an `Option` whose `None` means "what the operating system says", so a `null` in the file already reaches whoever left it alone when that meaning changes in a later version; the diff went, and with it the setting ids are what the struct serializes.

**Lock retries only where they can be a lock.** The retry first ran on every `PermissionDenied`, so a real permission problem waited most of a second before being reported; it now runs only for Windows' sharing, lock and access-denied errors. Reads retry too, although the settings are read at startup on the UI thread: a file being uploaded can refuse reads as well, and the user judged a frozen second at startup, only when a sync client holds the files, acceptable against losing the settings.

**The log names the machine by its random id, never the person.** `person()` - the OS's real name and the computer's name - was logged at startup. A log goes out with bug reports, so that sent personal information without the user choosing to, for no debugging value: telling peers' logs apart only needs the anonymous machine id. `process.status`, which answers local clients only, keeps `person`.
