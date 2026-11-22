# Entry Metadata

*2026 November 22*

Step 2 of the nodes menu plan gave every entry, in the library and in a project, what the nodes menu will group and search it by: `EntryMetadata { categories, keywords, description }`. A file's metadata is what its format declares (an ISF's `CATEGORIES` and `DESCRIPTION`, a particle rule's json5 block and its md block) merged with a `.clbmeta` sidecar beside it. The same step flattened the library's ids to paths, and turned a project entry's `tags` into one `folder`.

## Alternatives considered

**A sidecar file, vs keys of our own in an ISF's header.** An ISF could have carried keywords in a non-spec header key, but then it stops being exactly what the spec defines, and an image or a CSV has no header to put anything in. A `<file name>.clbmeta` json5 file next to the entry works for every format, and leaves the file itself untouched. The lists are joined and the sidecar's description wins over the format's.

**Metadata outside the version, vs part of the source.** `CopySource::version_hash` hashes the whole serialized source, so metadata kept on `CopySource` would count in it unless excluded field by field. Editing keywords is not a new version of the entry: if it were, every project's copies would show an update, and placing the entry again would add a second copy. So metadata lives beside the source, never in it: on `LibraryEntry` (the declared part and the sidecar's kept apart, merged when asked), and on `EntryInProject` in the document for every project entry.

**A copy holding its own metadata, vs reading the library's.** A project stands on its own (another machine, a library entry since removed), so a copy keeps the metadata it was given: a library copy when it is created, and again whenever placing reuses it (`ensure_copy`) or it is updated from its origin; an imported file at import and on update. A sidecar edit is not pushed into open projects as an edit: a copy may describe the older metadata until it is next reused or updated, which is what a placed UiNode running that copy should describe anyway. The menu reads the library entry's, since that is what placing places.

**The sidecar read off the UI thread and handed to the library (`SceneLibrary::set_sidecar`), vs the library re-reading it (`LibraryEntry::reload_sidecar(root)`, the plan).** Reading a file on the thread that owns the library would be slow work on the UI thread. The watcher already reads entries on the Blocking lane (`read_library_file_changes`), so a sidecar event is read there too and arrives as `LibraryFileChange::Sidecar`, which only sets the metadata: the entry keeps its parsed source, its interface and its version.

**A singular `folder: Option<String>`, vs the set of tags.** `tags` held at most one path per imported file ("Clips/Day 1"), and a folder has one parent. It is unrelated to metadata: it says where the user filed the entry in the project browser, not what the entry is.

**Library ids as paths at any depth, vs `<tab>/<category>/<name>`.** Where the menu shows an entry will come from its pins and its metadata (step 3), so the folder layout no longer carries meaning, and a file anywhere else was silently skipped. `LibraryEntryId { library, path }` names the file relative to its library, extension included; the shipped files moved to the library's root.
